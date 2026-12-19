use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Step,
      Value,
   },
};

const KEY: &[u8] = b"libdiscord.pending_message_actions";
const SAVE: &[u8] = b"pending message actions";
const ENDPOINTS: &str = "http/src/endpoints.rs";
const MESSAGES: &str = "client/src/ops/messages.rs";
const REFUSED: &[u8] = b"a pending message edit or delete was refused";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PendingDelete {
   pub record:    usize,
   pub remove:    Option<usize>,
   pub announced: Option<Announced>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Announced {
   pub remove: usize,
   pub notify: usize,
   pub event:  u64,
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
   if removes.is_empty() {
      let ours = |callee: &usize| replayed.contains(callee) && messages.contains(callee);
      let outer = steps.iter().copied().filter(ours).collect::<Vec<_>>();
      let mut copies = replayed
         .iter()
         .copied()
         .filter(ours)
         .filter_map(|callee| ix.func(callee).ok())
         .filter(|func| {
            func
               .callers()
               .iter()
               .all(|caller| caller.start == replay.start)
         })
         .flat_map(|func| {
            outer
               .iter()
               .filter_map(|&outer| {
                  Some((func.start, announced(ix, &func, &ix.func(outer).ok()?)?))
               })
               .collect::<Vec<_>>()
         })
         .collect::<Vec<_>>();
      copies.sort_unstable_by_key(|&(remove, announced)| (remove, announced.remove));
      copies.dedup();
      if copies.is_empty() {
         let mut inlined = steps
            .iter()
            .copied()
            .filter(|step| messages.contains(step) && !replayed.contains(step))
            .filter_map(|step| ix.func(step).ok())
            .filter_map(|func| inlined_removal(ix, &func, &replayed))
            .collect::<Vec<_>>();
         inlined.sort_unstable_by_key(|announced| announced.remove);
         inlined.dedup();
         let announced = crate::one("pending delete announced removal", &inlined)
            .map_err(|err| format!("pending delete removal copy matched 0 times; {err}"))?;
         return Ok(PendingDelete {
            record: record.start,
            remove: None,
            announced: Some(announced),
         });
      }
      let (remove, announced) = crate::one("pending delete removal copy", &copies)?;
      return Ok(PendingDelete {
         record: record.start,
         remove: Some(remove),
         announced: Some(announced),
      });
   }
   let [remove] = removes[..] else {
      return Err(format!(
         "pending delete removal matched {} times",
         removes.len()
      ));
   };
   Ok(PendingDelete {
      record: record.start,
      remove: Some(remove),
      announced: None,
   })
}

fn inlined_removal(
   ix: &Index<'_>,
   outer: &Func<'_>,
   replayed: &[usize],
) -> Option<Announced> {
   const MOST_SIZE: usize = 0x200;
   if outer.size() > MOST_SIZE {
      return None;
   }
   let mut steps = outer.steps();
   let end = steps.iter().position(|step| step.op == Op::Ret)?;
   steps.truncate(end);
   let calls = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Call(callee) => Some((at, callee)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let inlined = calls.iter().all(|(_, callee)| replayed.contains(callee));
   let [.., (before, _), _] = calls[..] else {
      return None;
   };
   if !inlined || calls.len() < 3 {
      return None;
   }
   let (same, rest) = steps.split_at(before + 1);
   notified(ix, same, rest).map(|found| {
      Announced {
         remove: outer.start,
         ..found
      }
   })
}

fn announced(ix: &Index<'_>, remove: &Func<'_>, outer: &Func<'_>) -> Option<Announced> {
   if remove.start == outer.start {
      return None;
   }
   let body = |func: &Func<'_>| {
      let mut steps = func.steps();
      let end = steps.iter().position(|step| step.op == Op::Ret)?;
      steps.truncate(end);
      Some(steps)
   };
   let (inner, steps) = (body(remove)?, body(outer)?);
   let shared = inner
      .iter()
      .zip(&steps)
      .take_while(|(left, right)| {
         left.op == right.op && left.writes == right.writes && left.len == right.len
      })
      .count();
   let (same, rest) = steps.split_at(shared);
   let calls = |steps: &[Step]| {
      steps
         .iter()
         .filter(|step| matches!(step.op, Op::Call(_)))
         .count()
   };
   let leaves = |steps: &[Step]| {
      !steps.iter().any(|step| {
         matches!(
            step.op,
            Op::Call(_) | Op::Jump(_) | Op::Branch(_) | Op::Store { .. } | Op::StorePair { .. }
         )
      })
   };
   if calls(same) < 2 || !leaves(&inner[shared..]) {
      return None;
   }
   notified(ix, same, rest).map(|found| {
      Announced {
         remove: outer.start,
         ..found
      }
   })
}

fn notified(ix: &Index<'_>, same: &[Step], rest: &[Step]) -> Option<Announced> {
   let leaves = |steps: &[Step]| {
      !steps.iter().any(|step| {
         matches!(
            step.op,
            Op::Call(_) | Op::Jump(_) | Op::Branch(_) | Op::Store { .. } | Op::StorePair { .. }
         )
      })
   };
   let call = rest
      .iter()
      .position(|step| matches!(step.op, Op::Call(_)))?;
   let Op::Call(notify) = rest[call].op else {
      return None;
   };
   if !leaves(&rest[call + 1..]) {
      return None;
   }
   let (store, event) = (ix.isa.arg(0)?, ix.isa.arg(1)?);
   let saved = same.iter().enumerate().find_map(|(at, step)| {
      match step.op {
         Op::Move { dst, src } if src == store => Some((at, dst)),
         _ => None,
      }
   })?;
   let mut tag = None;
   let mut written = None;
   let mut passed = None;
   let mut holder = false;
   for step in &rest[..call] {
      match step.op {
         Op::Imm { reg, value } => tag = Some((reg, value)),
         Op::Store {
            value: Value::Reg(reg),
            base,
            offset,
            size: 8,
         } if written.is_none() && base != saved.1 => {
            let (held, value) = tag?;
            if held != reg {
               return None;
            }
            written = Some((base, offset, value));
         },
         Op::Offset { reg, base, offset } if reg == event => passed = Some((base, offset)),
         Op::Move { dst, src } if dst == store && src == saved.1 => holder = true,
         _ => return None,
      }
   }
   let (base, offset, value) = written?;
   let kept = !same[saved.0 + 1..]
      .iter()
      .chain(&rest[..call])
      .any(|step| step.writes & (1 << saved.1) != 0);
   (holder && kept && passed == Some((base, offset))).then_some(Announced {
      remove: 0,
      notify,
      event: value,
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
