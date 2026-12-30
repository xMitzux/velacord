use iced_x86::Mnemonic;
use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      FuncList,
      Native,
      Op,
      Step,
      flow::{
         self,
         Val,
      },
   },
   locate::{
      PatchOfCode,
      check_entry_for_hook,
   },
   pick::Pick,
};

pub fn checks_http_source(ix: &CodeMap<'_>) -> Found<PatchOfCode> {
   const SINK: u8 = 2;
   const MOVE_TO_EDI: u8 = 0xBF;
   let kind = ix.isa.takes(0)?;
   let fallback = ix.literal(
      b"video: GStreamer has no http(s) source plugin (souphttpsrc); fetching through the app's HTTP client",
   );
   let mut sites = Vec::new();
   for func in fallback.iter() {
      for window in func.steps().windows(4) {
         let asks = matches!(
            ix.bytes(window[0].at),
            Some([MOVE_TO_EDI, 1 | SINK, 0, 0, 0])
         );
         let call = window[1..].iter().find(|step| flow::calls(step));
         let before = window[1..].iter().take_while(|step| !flow::calls(step));
         let kept = before.clone().all(|step| !step.sets(kind));
         if asks && kept && call.is_some_and(|call| call.op == Op::Other) {
            sites.push(window[0].at + 1);
         }
      }
   }
   PatchOfCode::at(
      ix,
      sites
         .into_iter()
         .single("checking where an HTTP video comes from")?,
      &[SINK],
   )
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct OtherWaysToPlay {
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
   fn among(users: &FuncList<'_>, wanted: impl Fn(&Self) -> bool) -> Vec<Self> {
      let mut found = Vec::new();
      for body in users.iter().map(Func::flat_body) {
         let calls = body.calls().map(|(line, callee)| {
            Self {
               site: line.step.at,
               callee,
               table: line.arg(1),
               len: line.arg(2),
            }
         });
         found.extend(calls.filter(&wanted));
      }
      found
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

fn refuse(lookups: &[Lookup], flaw: impl Fn(&Lookup) -> Option<String>) -> Found<()> {
   lookups.iter().find_map(flaw).map_or(Ok(()), Err)
}

pub fn other_ways_to_play(ix: &CodeMap<'_>) -> Found<OtherWaysToPlay> {
   let (table, len) = table_to_fall_back_on(ix)?;
   let checks = Lookup::among(&ix.funcs(ix.uses(table)), |check| {
      check.table == Val::Addr(table)
   });
   refuse(&checks, |check| {
      let Lookup {
         site, len: read, ..
      } = check;
      (*read != Val::Imm(len))
         .then(|| format!("{read:?} is what {site:#x} takes from the video fallbacks"))
   })?;
   let callees = checks.iter().map(|check| check.callee);
   let contains = callees.agreed("video fallback lookup")?;
   let named = ix.call_sites(contains);
   refuse(&checks, |Lookup { site, .. }| {
      let is_real = named.contains(site);
      (!is_real).then(|| format!("{site:#x} doesn't really call {contains:#x}"))
   })?;
   let sites = ix.func(contains)?.plain_call_places();
   let users = ix.funcs(sites.iter().copied());
   let calls = Lookup::among(&users, |call| call.callee == contains);
   let (called, read) = (sites.len(), calls.len());
   if called != read {
      return Err(format!(
         "{contains:#x} is called {called} times, {read} are read"
      ));
   }
   refuse(&calls, |call| {
      let Lookup {
         site, len: read, ..
      } = call;
      (!call.is_allowlist(len)).then(|| format!("{site:#x} looks {read:?} up in something else"))
   })?;
   check_entry_for_hook(ix, contains)?;
   Ok(OtherWaysToPlay { table, contains })
}

fn table_to_fall_back_on(ix: &CodeMap<'_>) -> Found<(usize, u64)> {
   const ENTRY: usize = 32;
   const ELEMENT: usize = 16;
   const WITH_VP9: [[&str; 2]; 3] = [["vpx", "vp8dec"], ["vpx", "vp9dec"], ["dav1d", "dav1ddec"]];
   const LAST: &str = WITH_VP9[2][1];
   let names = |at: usize, text: &str| {
      let slot = [at, at + 8].map(|at| ix.image.one_word_from(at));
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
      .flat_map(|name| ix.image.words_leading_to(name))
      .collect::<Vec<_>>();
   let known = [WITH_VP9.to_vec(), vec![WITH_VP9[0], WITH_VP9[2]]];
   let tables = known.iter().flat_map(|entries| {
      let last = (entries.len() - 1) * ENTRY + ELEMENT;
      let starts = ends.iter().filter_map(move |end| end.checked_sub(last));
      let tables = starts.filter(|&table| lists(table, entries));
      tables.map(|table| (table, entries.len() as u64))
   });
   tables.agreed("table of video fallbacks")
}

pub fn scaler_for_va(ix: &CodeMap<'_>) -> Found<PatchOfCode> {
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
   PatchOfCode::always(ix, &skips.into_iter().single("finding the VA scaler")?)
}

fn skips_scaler(ix: &CodeMap<'_>, site: usize) -> Option<Step> {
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
