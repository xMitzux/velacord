use crate::{
   Found,
   index::{
      Func,
      Index,
   },
};

const KEY: &[u8] = b"libdiscord.pending_message_actions";
const SAVE: &[u8] = b"pending message actions";
const ENDPOINTS: &str = "http/src/endpoints.rs";
const MESSAGES: &str = "client/src/ops/messages.rs";
const REFUSED: &[u8] = b"a pending message edit or delete was refused";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PendingDelete {
   pub record: usize,
   pub remove: usize,
}

pub fn pending_delete(ix: &Index<'_>) -> Found<PendingDelete> {
   let keyed = key_users(ix);
   let save = keyed
      .iter()
      .filter(|func| names(ix, func, SAVE))
      .copied()
      .collect::<Vec<_>>();
   let [save] = save[..] else {
      return Err(format!("pending actions save matched {} times", save.len()));
   };
   let load = keyed
      .iter()
      .filter(|func| func.start != save.start)
      .copied()
      .collect::<Vec<_>>();
   let [load] = load[..] else {
      return Err(format!("pending actions load matched {} times", load.len()));
   };
   let both = load.flat_callers().and(&save.flat_callers());
   let starts = both.iter().map(|func| func.start).collect::<Vec<_>>();
   let routed = ix
      .source(ENDPOINTS)
      .iter()
      .map(|func| func.start)
      .collect::<Vec<_>>();
   let record = both
      .filter(|func| {
         let callers = func.flat_callers();
         !func.calls().iter().any(|callee| starts.contains(callee))
            && callers.iter().any(|caller| routed.contains(&caller.start))
            && !callers.iter().any(|caller| starts.contains(&caller.start))
      })
      .one("pending action record")?;

   let replay = ix.literal(REFUSED).one("pending action replay")?;
   let replayed = replay.calls();
   let mut steps = record
      .flat_callers()
      .iter()
      .flat_map(Func::calls)
      .collect::<Vec<_>>();
   steps.sort_unstable();
   steps.dedup();
   let messages = ix
      .source(MESSAGES)
      .iter()
      .map(|func| func.start)
      .collect::<Vec<_>>();
   let mut removes = steps
      .iter()
      .filter_map(|&step| ix.func(step).ok())
      .flat_map(|step| step.calls())
      .filter(|callee| replayed.contains(callee) && messages.contains(callee))
      .filter(|&callee| {
         ix.func(callee).is_ok_and(|func| {
            let callers = func.callers();
            callers.len() == 2
               && callers.iter().any(|caller| caller.start == replay.start)
               && callers
                  .iter()
                  .all(|caller| caller.start == replay.start || steps.contains(&caller.start))
         })
      })
      .collect::<Vec<_>>();
   removes.sort_unstable();
   removes.dedup();
   let [remove] = removes[..] else {
      return Err(format!(
         "pending delete removal matched {} times",
         removes.len()
      ));
   };
   Ok(PendingDelete {
      record: record.start,
      remove,
   })
}

fn key_users<'ix>(ix: &'ix Index<'ix>) -> Vec<Func<'ix>> {
   let mut found = Vec::new();
   for hit in ix.text(KEY) {
      found.extend(ix.loaders(hit..hit + 1));
      for slot in ix.strs_over(hit) {
         if slot.ptr == hit && slot.len == KEY.len() {
            found.extend(ix.loaders(slot.slot..slot.slot + 1));
         }
      }
   }
   found.sort_unstable_by_key(|func| func.start);
   found.dedup_by_key(|func| func.start);
   found
}

fn names(ix: &Index<'_>, func: &Func<'_>, needle: &[u8]) -> bool {
   ix.literal(needle)
      .iter()
      .any(|named| named.start == func.start)
}
