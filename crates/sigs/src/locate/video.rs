use iced_x86::Mnemonic;
use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Func,
      Index,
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
      entry_hookable,
   },
   pick::Pick,
};

pub fn http_source_check(ix: &Index<'_>) -> Found<CodePatch> {
   const SINK: u8 = 2;
   const MOV_EDI: u8 = 0xBF;
   let kind = ix.isa.takes(0)?;
   let fallback = ix.literal(
      b"video: GStreamer has no http(s) source plugin (souphttpsrc); fetching through the app's HTTP client",
   );
   let mut sites = Vec::new();
   for func in fallback.iter() {
      for window in func.steps().windows(4) {
         let asks = matches!(ix.bytes(window[0].at), Some([MOV_EDI, 1 | SINK, 0, 0, 0]));
         let call = window[1..].iter().find(|step| flow::calls(step));
         let before = window[1..].iter().take_while(|step| !flow::calls(step));
         let kept = before.clone().all(|step| !step.sets(kind));
         if asks && kept && call.is_some_and(|call| call.op == Op::Other) {
            sites.push(window[0].at + 1);
         }
      }
   }
   CodePatch::at(ix, sites.into_iter().single("HTTP video source check")?, &[
      SINK,
   ])
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VideoFallbacks {
   pub table:    usize,
   pub contains: usize,
}

struct Lookup {
   site:   usize,
   callee: usize,
   table:  Val,
   len:    Val,
}

impl Lookup {
   fn all_in(func: &Func<'_>) -> Vec<Self> {
      let body = func.flat_body();
      let calls = body.lines().filter_map(|line| {
         Some(Self {
            site:   line.step.at,
            callee: line.op().callee()?,
            table:  line.arg(1),
            len:    line.arg(2),
         })
      });
      calls.collect()
   }

   const fn is_allowlist(&self, fallbacks: u64) -> bool {
      const SHIPPED: u64 = 22;
      match (self.table, self.len) {
         (_, Val::Imm(len)) => len == fallbacks || len == SHIPPED,
         (Val::Addr(_), _) => false,
         _ => true,
      }
   }
}

pub fn video_fallbacks(ix: &Index<'_>) -> Found<VideoFallbacks> {
   let (table, len) = fallback_table(ix)?;
   let users = ix.funcs(ix.uses(table));
   let checks = users.iter().flat_map(Lookup::all_in);
   let checks = checks
      .filter(|check| check.table == Val::Addr(table))
      .collect::<Vec<_>>();
   if let Some(other) = checks.iter().find(|check| check.len != Val::Imm(len)) {
      return Err(format!(
         "{:#x} reads {:?} video fallbacks",
         other.site, other.len
      ));
   }
   let callees = checks.iter().map(|check| check.callee);
   let contains = callees.agreed("video fallback lookup")?;
   let sites = ix.call_sites(contains);
   if let Some(missing) = checks.iter().find(|check| !sites.contains(&check.site)) {
      return Err(format!(
         "{:#x} doesn't really call {contains:#x}",
         missing.site
      ));
   }
   let sites = ix.func(contains)?.flat_call_sites();
   let users = ix.funcs(sites.iter().copied());
   let calls = users.iter().flat_map(Lookup::all_in);
   let calls = calls
      .filter(|call| call.callee == contains)
      .collect::<Vec<_>>();
   if calls.len() != sites.len() {
      return Err(format!(
         "{contains:#x} is called {} times, {} are read",
         sites.len(),
         calls.len()
      ));
   }
   if let Some(other) = calls.iter().find(|call| !call.is_allowlist(len)) {
      return Err(format!(
         "{:#x} looks {:?} up in something else",
         other.site, other.len
      ));
   }
   entry_hookable(ix, contains)?;
   Ok(VideoFallbacks { table, contains })
}

fn fallback_table(ix: &Index<'_>) -> Found<(usize, u64)> {
   const ENTRY: usize = 32;
   const ELEMENT: usize = 16;
   const WITH_VP9: [[&str; 2]; 3] = [["vpx", "vp8dec"], ["vpx", "vp9dec"], ["dav1d", "dav1ddec"]];
   const LAST: &str = WITH_VP9[2][1];
   let names = |at: usize, text: &str| {
      let slot = [at, at + 8].map(|at| ix.image.read_usize(at));
      let [Some(ptr), Some(len)] = slot else {
         return false;
      };
      len == text.len() && ix.image.read(ptr, len) == Some(text.as_bytes())
   };
   let lists = |table: usize, entries: &[[&str; 2]]| {
      entries.iter().zip(0..).all(|([plugin, element], at)| {
         let entry = table + at * ENTRY;
         names(entry, plugin) && names(entry + ELEMENT, element)
      })
   };
   let ends = ix.text(LAST.as_bytes()).into_iter();
   let ends = ends
      .flat_map(|name| ix.image.pointers_to(name))
      .collect::<Vec<_>>();
   let known = [WITH_VP9.to_vec(), vec![WITH_VP9[0], WITH_VP9[2]]];
   let tables = known.iter().flat_map(|entries| {
      let last = (entries.len() - 1) * ENTRY + ELEMENT;
      let starts = ends.iter().filter_map(move |end| end.checked_sub(last));
      let tables = starts.filter(|&table| lists(table, entries));
      tables.map(|table| (table, entries.len() as u64))
   });
   tables.agreed("video fallback table")
}

pub fn va_scaler(ix: &Index<'_>) -> Found<CodePatch> {
   const STUB: usize = 16;
   let mut sites = Vec::new();
   for text in ix.text(b"\0vapostproc\0") {
      for site in ix.uses(text + 1) {
         sites.push(site);
         let stub = ix.function(site).filter(|func| func.size() <= STUB);
         sites.extend(stub.into_iter().flat_map(|stub| ix.call_sites(stub.start)));
      }
   }
   let skips = sites.into_iter().filter_map(|site| skips_scaler(ix, site));
   let mut skips = skips.collect::<Vec<_>>();
   skips.sort_unstable_by_key(|skip| skip.at);
   skips.dedup_by_key(|skip| skip.at);
   CodePatch::always(ix, &skips.into_iter().single("VA scaler lookup")?)
}

fn skips_scaler(ix: &Index<'_>, site: usize) -> Option<Step> {
   const BEFORE: usize = 4;
   const AFTER: usize = 6;
   let is_skip = |step: &&Step| {
      step.op.is_branch() && !matches!(step.native, Native::X86(kind) if kind != Mnemonic::Jne)
   };
   let is_failure = |step: &&Step| {
      matches!(
         step.native,
         Native::X86(Mnemonic::Je)
            | Native::Arm64(Insn::Cbz {
               rt: 0,
               nonzero: false,
               ..
            })
      )
   };
   let steps = ix.function(site)?.steps();
   let at = steps.iter().position(|step| step.at == site)?;
   let skip = steps[..at].iter().rev().take(BEFORE).find(is_skip)?;
   let failure = steps[at + 1..].iter().take(AFTER).find(is_failure)?;
   (failure.op.is_branch() && skip.op == failure.op).then_some(*skip)
}
