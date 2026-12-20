use crate::{
   Found,
   index::{
      Index,
      Op,
      flow,
   },
   one,
};

const SOURCE: &str = "sidebar/dms.rs";
const LOOKUP_MOST: usize = 0x200;
const CHANNELS_READERS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DmList {
   pub row:      usize,
   pub lookup:   usize,
   pub channels: usize,
}

pub fn dm_list(ix: &Index<'_>) -> Found<DmList> {
   let drawn = ix.source(SOURCE);
   if drawn.is_empty() {
      return Err(format!("nothing is built in {SOURCE}"));
   }
   let inside = drawn.iter().map(|func| func.start).collect::<Vec<usize>>();
   let mut found = Vec::new();
   for row in drawn.iter() {
      let calls = row.calls();
      let mut seen = Vec::new();
      for &lookup in &calls {
         if inside.contains(&lookup) || seen.contains(&lookup) {
            continue;
         }
         seen.push(lookup);
         let Ok(func) = ix.func(lookup) else {
            continue;
         };
         if func.size() > LOOKUP_MOST || func.callers().len() != 1 {
            continue;
         }
         let mut inner = func.calls();
         inner.sort_unstable();
         inner.dedup();
         inner.retain(|channels| {
            calls.contains(channels)
               && !inside.contains(channels)
               && ix
                  .func(*channels)
                  .is_ok_and(|func| func.callers().len() <= CHANNELS_READERS)
         });
         if let [channels] = inner[..]
            && passes_index(ix, row.start, lookup)
         {
            found.push(DmList {
               row: row.start,
               lookup,
               channels,
            });
         }
      }
   }
   found.sort_unstable_by_key(|found| (found.row, found.lookup));
   found.dedup();
   let found = one("the DM list's row and its channel lookup", &found)?;
   crate::locate::entry_hookable(ix, found.row)?;
   Ok(found)
}

fn passes_index(ix: &Index<'_>, row: usize, lookup: usize) -> bool {
   let (Some(index), Some(wanted)) = (ix.isa.slot_arg(2), ix.isa.arg(2)) else {
      return false;
   };
   let Ok(func) = ix.func(row) else {
      return false;
   };
   let mut passed = false;
   flow::follow(ix.isa, &func.flat_steps(), index, |step, holds| {
      if step.op == Op::Call(lookup) && holds(wanted) {
         passed = true;
      }
   });
   passed
}
