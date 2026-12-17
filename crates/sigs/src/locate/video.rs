use iced_x86::Mnemonic;
use phoenix_hook::{
   arm64::Insn,
   image::Image,
};

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Op,
      Step,
      flow::{
         self,
         Val,
      },
   },
   locate::{
      CodePatch,
      arm64_b,
   },
   one,
};

const URI_SINK: [u8; 5] = [0xbf, 1, 0, 0, 0];
const URI_SOURCE: [u8; 5] = [0xbf, 2, 0, 0, 0];

pub fn http_source_check(ix: &Index<'_>) -> Found<CodePatch> {
   let arg0 = ix.isa.arg(0).ok_or("no first argument register")?;
   let fallback = ix.literal(
      b"video: GStreamer has no http(s) source plugin (souphttpsrc); fetching through the app's HTTP client",
   );
   let sites = fallback
      .iter()
      .flat_map(|func| {
         func
            .steps()
            .windows(4)
            .filter_map(|window| {
               let [kind, rest @ ..] = window else {
                  return None;
               };
               let call = rest.iter().position(flow::calls)?;
               (rest[call].op == Op::Other
                  && rest[..call].iter().all(|step| step.writes & 1 << arg0 == 0)
                  && [URI_SINK, URI_SOURCE]
                     .iter()
                     .any(|asks| ix.image.read(kind.at, asks.len()) == Some(&asks[..])))
               .then_some(kind.at + 1)
            })
            .collect::<Vec<_>>()
      })
      .collect::<Vec<_>>();
   CodePatch::at(ix, one("HTTP video source check", &sites)?, &[2])
}

const FALLBACKS: [&[(&[u8], &[u8])]; 2] = [
   &[
      (b"vpx", b"vp8dec"),
      (b"vpx", b"vp9dec"),
      (b"dav1d", b"dav1ddec"),
   ],
   &[(b"vpx", b"vp8dec"), (b"dav1d", b"dav1ddec")],
];
const ALLOWLIST_LEN: u64 = 22;
const ENTRY: usize = 32;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VideoFallbacks {
   pub table:    usize,
   pub contains: usize,
}

pub fn video_fallbacks(ix: &Index<'_>) -> Found<VideoFallbacks> {
   let (table, len) = fallback_table(ix.image)?;
   let len = Val::Imm(len as u64);
   let checks = calls_passing(ix, ix.loaders(table..table + 1), |passed| {
      passed == Val::Addr(table)
   })?;
   if checks.is_empty() {
      return Err(format!(
         "no call passes the video fallback table {table:#x}"
      ));
   }
   let mut callees = checks
      .iter()
      .map(|call| {
         if call.len == len {
            Ok(call.callee)
         } else {
            Err(format!(
               "{:#x} checks the video fallbacks with length {:?}",
               call.site, call.len
            ))
         }
      })
      .collect::<Found<Vec<_>>>()?;
   callees.sort_unstable();
   callees.dedup();
   let contains = one("video fallback contains", &callees)?;
   let sites = ix.call_sites(contains);
   if let Some(missing) = checks.iter().find(|call| !sites.contains(&call.site)) {
      return Err(format!(
         "{:#x} is no call site of {contains:#x}",
         missing.site
      ));
   }
   let flat = ix.func(contains)?.flat_call_sites();
   let mut users = flat
      .iter()
      .filter_map(|&site| ix.function(site))
      .collect::<Vec<_>>();
   users.sort_unstable_by_key(|func| func.start);
   users.dedup_by_key(|func| func.start);
   let calls = calls_passing(ix, users, |_| true)?
      .into_iter()
      .filter(|call| call.callee == contains)
      .collect::<Vec<_>>();
   if calls.len() != flat.len() {
      return Err(format!(
         "{} of {contains:#x}'s {} calls decode",
         calls.len(),
         flat.len()
      ));
   }
   let runtime_slice =
      |call: &Check| !matches!(call.table, Val::Addr(_)) && !matches!(call.len, Val::Imm(_));
   if let Some(other) = calls
      .iter()
      .find(|call| call.len != len && call.len != Val::Imm(ALLOWLIST_LEN) && !runtime_slice(call))
   {
      return Err(format!(
         "{:#x} calls {contains:#x} with length {:?}, not an allowlist check",
         other.site, other.len
      ));
   }
   crate::locate::entry_hookable(ix, contains)?;
   Ok(VideoFallbacks {
      table,
      contains,
   })
}

fn fallback_table(image: &Image<'_>) -> Found<(usize, usize)> {
   let holds = |slot: usize, text: &[u8]| {
      image.read_usize(slot + 8) == Some(text.len())
         && image
            .read_usize(slot)
            .and_then(|ptr| image.read(ptr, text.len()))
            == Some(text)
   };
   let is_table = |table: usize, entries: &[(&[u8], &[u8])]| {
      entries.iter().enumerate().all(|(index, &(plugin, element))| {
         let entry = table + index * ENTRY;
         holds(entry, plugin) && holds(entry + 16, element)
      })
   };
   let slots = image
      .find_data(b"dav1ddec")
      .into_iter()
      .flat_map(|name| image.pointers_to(name))
      .collect::<Vec<_>>();
   let mut tables = FALLBACKS
      .iter()
      .flat_map(|entries| {
         let last = (entries.len() - 1) * ENTRY + 16;
         slots
            .iter()
            .filter_map(move |slot| slot.checked_sub(last))
            .filter(|&table| is_table(table, entries))
            .map(|table| (table, entries.len()))
      })
      .collect::<Vec<_>>();
   tables.sort_unstable();
   tables.dedup();
   one("video fallback table", &tables)
}

struct Check {
   site:   usize,
   callee: usize,
   table:  Val,
   len:    Val,
}

fn calls_passing<'ix>(
   ix: &'ix Index<'ix>,
   funcs: impl IntoIterator<Item = Func<'ix>>,
   keep: impl Fn(Val) -> bool,
) -> Found<Vec<Check>> {
   let table_arg = ix.isa.arg(1).ok_or("no register for the table")?;
   let len_arg = ix.isa.arg(2).ok_or("no register for the length")?;
   let mut checks = Vec::new();
   for func in funcs {
      flow::walk(ix.isa, &func.flat_steps(), |_, step, regs| {
         let Op::Call(callee) = step.op else {
            return;
         };
         let table = regs[usize::from(table_arg)];
         if keep(table) {
            checks.push(Check {
               site: step.at,
               callee,
               table,
               len: regs[usize::from(len_arg)],
            });
         }
      });
   }
   Ok(checks)
}

pub fn va_scaler(ix: &Index<'_>) -> Found<CodePatch> {
   const BEFORE: usize = 4;
   const AFTER: usize = 6;
   const STUB: usize = 4 * 4;
   let mut sites = Vec::new();
   for text in ix.text(b"\0vapostproc\0") {
      for (site, _) in ix.loads_of(text + 1..text + 2) {
         sites.push(site);
         if let Some(stub) = ix.function(site).filter(|func| func.size() <= STUB) {
            sites.extend(ix.call_sites(stub.start));
         }
      }
   }
   let skips_lookup = |step: &Step| {
      match step.native {
         Native::X86(mnemonic) => mnemonic == Mnemonic::Jne,
         _ => matches!(step.op, Op::Branch(_)),
      }
   };
   let lookup_failed = |step: &Step| {
      match step.native {
         Native::X86(mnemonic) => mnemonic == Mnemonic::Je,
         Native::Arm64(insn) => {
            matches!(insn, Insn::Cbz {
               rt: 0,
               nonzero: false,
               ..
            })
         },
         Native::Thumb(_) => false,
      }
   };
   let mut skips = sites
      .into_iter()
      .filter_map(|site| {
         let steps = ix.function(site)?.steps();
         let at = steps.iter().position(|step| step.at == site)?;
         let skip = steps[at.saturating_sub(BEFORE)..at]
            .iter()
            .rfind(|step| skips_lookup(step))?;
         let fails = steps[at + 1..steps.len().min(at + 1 + AFTER)]
            .iter()
            .find(|step| lookup_failed(step))?;
         match (skip.op, fails.op) {
            (Op::Branch(target), Op::Branch(failed)) if target == failed => Some((skip.at, target)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   skips.sort_unstable();
   skips.dedup();
   let (site, target) = one("VA scaler lookup", &skips)?;
   if ix.isa == Isa::Aarch64 {
      return CodePatch::at(ix, site, &arm64_b(site, target)?.to_le_bytes());
   }
   match ix.image.read(site, 2) {
      Some([0x75, _]) => CodePatch::at(ix, site, &[0xEB]),
      Some([0x0F, 0x85]) => CodePatch::at(ix, site, &[0x90, 0xE9]),
      _ => Err(format!("VA scaler branch at {site:#x} is no jne")),
   }
}
