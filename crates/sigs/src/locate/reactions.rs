use std::collections::HashMap;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   locate::{
      arg_offset,
      seeded_steps,
   },
};

pub const SHIPPED: u8 = 3;
const REACH: usize = 10;

pub fn quick_reaction_take(ix: &Index<'_>) -> Found<usize> {
   let takes = |mut callees: Vec<usize>| {
      callees.sort_unstable();
      callees.dedup();
      callees
         .into_iter()
         .filter_map(|callee| take_site(ix, &ix.func(callee).ok()?))
         .collect::<Vec<_>>()
   };
   let direct = takes(
      ix.source("chat/list.rs")
         .iter()
         .flat_map(Func::calls)
         .collect(),
   );
   if !direct.is_empty() {
      return crate::one("quick reaction take", &direct);
   }
   let deeper = takes(
      ix.source("chat/state.rs")
         .iter()
         .flat_map(Func::calls)
         .filter_map(|callee| ix.func(callee).ok())
         .flat_map(|func| func.calls())
         .collect(),
   );
   if !deeper.is_empty() {
      return crate::one("quick reaction take", &deeper);
   }
   let modal = takes(
      ix.source("chat/modal.rs")
         .iter()
         .flat_map(Func::calls)
         .collect(),
   );
   crate::one("quick reaction take", &modal)
}

#[must_use]
pub fn count(isa: Isa, code: [u8; 4]) -> Option<u8> {
   if isa != Isa::Aarch64 {
      return (code[1..] == [0, 0, 0]).then_some(code[0]);
   }
   let word = u32::from_le_bytes(code);
   if word & 0x7FE0_0000 != 0x5280_0000 {
      return None;
   }
   u8::try_from((word >> 5) & 0xFFFF).ok()
}

#[must_use]
pub fn with_count(isa: Isa, code: [u8; 4], count: u8) -> [u8; 4] {
   if isa != Isa::Aarch64 {
      return u32::from(count).to_le_bytes();
   }
   let word = u32::from_le_bytes(code) & !(0xFFFF << 5);
   (word | u32::from(count) << 5).to_le_bytes()
}

fn take_site(ix: &Index<'_>, func: &Func<'_>) -> Option<usize> {
   let steps = func.steps();
   let tests = steps
      .windows(2)
      .filter(|pair| {
         matches!(pair[0].op, Op::Cmp { value, .. } if value == u64::from(SHIPPED))
            && matches!(pair[1].op, Op::Branch(_))
      })
      .count();
   if tests != 1 {
      return None;
   }
   let takes = (0..steps.len())
      .filter_map(|at| {
         let near = &steps[at.saturating_sub(REACH)..(at + REACH).min(steps.len())];
         take_store(ix.isa, near, at.min(REACH))
      })
      .collect::<Vec<_>>();
   let [take] = takes[..] else {
      return None;
   };
   let code = ix.image.read(take, 4)?.try_into().ok()?;
   (count(ix.isa, code) == Some(SHIPPED)).then_some(take)
}

fn take_store(isa: Isa, steps: &[Step], at: usize) -> Option<usize> {
   let three = u64::from(SHIPPED);
   let (store, code) = match steps[at].op {
      Op::Store {
         value: Value::Imm(value),
         ..
      } if value == three => {
         (
            at,
            steps[at].at + usize::from(steps[at].len).checked_sub(4)?,
         )
      },
      Op::Imm { reg, value } if value == three => {
         let stored = steps[at + 1..].iter().position(|step| {
            match step.op {
               Op::Store {
                  value: Value::Reg(from),
                  ..
               } => from == reg,
               Op::StorePair { values, .. } => values[1] == reg,
               _ => false,
            }
         })?;
         if steps[at + 1..at + 1 + stored]
            .iter()
            .any(|step| step.writes & (1 << reg) != 0)
         {
            return None;
         }
         (at + 1 + stored, steps[at].at)
      },
      _ => return None,
   };
   let (base, field) = match steps[store].op {
      Op::Store {
         base,
         offset,
         size: 8,
         ..
      } => (base, offset),
      Op::StorePair {
         base,
         offset,
         size: 8,
         ..
      } => (base, offset + 8),
      _ => return None,
   };
   let call = store
      + steps[store..]
         .iter()
         .position(|step| matches!(step.op, Op::Call(_)))?;
   if steps[store + 1..call]
      .iter()
      .any(|step| step.writes & (1 << base) != 0)
   {
      return None;
   }
   let arg = isa.slot_arg(0)?;
   let start = if base == arg {
      0
   } else {
      let last = steps[..call]
         .iter()
         .rev()
         .find(|step| step.writes & (1 << arg) != 0)?;
      match last.op {
         Op::Offset {
            reg,
            base: from,
            offset,
         } if reg == arg && from == base => offset,
         _ => return None,
      }
   };
   if field <= start {
      return None;
   }
   let mut laid_out = steps[at..store].iter().any(|step| {
      matches!(step.op, Op::Store { base: to, offset, .. } | Op::StorePair { base: to, offset, .. }
         if to == base && offset == start)
   });
   for step in steps[..at].iter().rev() {
      let offset = match step.op {
         Op::Store {
            base: to, offset, ..
         }
         | Op::StorePair {
            base: to, offset, ..
         } if to == base => offset,
         _ => break,
      };
      if offset < start || offset >= field {
         return None;
      }
      laid_out |= offset == start;
   }
   laid_out.then_some(code)
}

const NEEDS_NITRO: &[u8] = b"super reactions need Nitro";
const STATE_REACH: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReactionPoll {
   pub poll:  usize,
   pub state: isize,
   pub burst: isize,
}

pub fn reaction_polls(ix: &Index<'_>) -> Found<Vec<ReactionPoll>> {
   let mut polls = ix
      .literal(NEEDS_NITRO)
      .iter()
      .filter_map(|func| reaction_poll(ix, func))
      .collect::<Vec<_>>();
   polls.sort_unstable_by_key(|poll| poll.poll);
   polls.dedup();
   if polls.is_empty() {
      return Err("no reaction future reads its burst flag".into());
   }
   Ok(polls)
}

fn reaction_poll(ix: &Index<'_>, func: &Func<'_>) -> Option<ReactionPoll> {
   let ops = through_future(ix, func.flat_steps(), ix.isa.slot_arg(0)?);
   let state = state_byte(&ops)?;
   let burst = state + 1;
   let reads = |at: isize| {
      ops.iter().any(|op| {
         match *op {
            Op::Load {
               base: FUTURE,
               offset,
               size: size @ (1 | 2),
               ..
            } => (offset..offset + isize::from(size)).contains(&at),
            Op::CmpMem {
               base: FUTURE,
               offset,
               size: 1,
               ..
            }
            | Op::TestMem {
               base: FUTURE,
               offset,
               size: 1,
               ..
            } => offset == at,
            _ => false,
         }
      })
   };
   (reads(burst) && reads(burst + 1) && !writes(&ops, burst..burst + 2)).then_some(
      ReactionPoll {
         poll: func.start,
         state,
         burst,
      },
   )
}

fn state_byte(ops: &[Op]) -> Option<isize> {
   for op in ops.iter().take(STATE_REACH) {
      match *op {
         Op::Load {
            base: FUTURE,
            offset,
            size: 1,
            ..
         } => return Some(offset),
         Op::Call(_) | Op::Jump(_) | Op::Branch(_) | Op::Ret => return None,
         _ => {},
      }
   }
   None
}

const FUTURE: Reg = 0xFF;

fn through_future(ix: &Index<'_>, steps: Vec<Step>, entry: Reg) -> Vec<Op> {
   let steps = seeded_steps(ix, steps, &[(entry, 0)]);
   let mut spills = HashMap::<isize, isize>::new();
   let mut ops = Vec::with_capacity(steps.len());
   flow::walk(ix.isa, &steps, |_, step, regs| {
      let future = |reg: Reg| {
         match regs.get(usize::from(reg)).copied()? {
            Val::Spilled { slot, bias } => spills.get(&slot).map(|by| by + bias),
            value => arg_offset(value),
         }
      };
      let frame = |base: Reg, offset: isize| {
         match regs.get(usize::from(base)).copied()? {
            value @ Val::Stack(at) if arg_offset(value).is_none() => Some(at + offset),
            _ => None,
         }
      };
      let base = match step.op {
         Op::Offset { base, .. }
         | Op::Load { base, .. }
         | Op::LoadIndexed { base, .. }
         | Op::Store { base, .. }
         | Op::LoadPair { base, .. }
         | Op::StorePair { base, .. }
         | Op::CmpMem { base, .. }
         | Op::TestMem { base, .. }
         | Op::Atomic { base, .. } => Some(base),
         _ => None,
      };
      let spilled = match step.op {
         Op::Store {
            value,
            base,
            offset,
            size,
         } => {
            let held = match value {
               Value::Reg(value) if size == 8 => future(value),
               _ => None,
            };
            frame(base, offset).map(|slot| vec![(slot, held)])
         },
         Op::StorePair {
            values,
            base,
            offset,
            size,
         } => {
            frame(base, offset).map(|slot| {
               let width = isize::from(size);
               let held = |value| if size == 8 { future(value) } else { None };
               vec![(slot, held(values[0])), (slot + width, held(values[1]))]
            })
         },
         _ => None,
      };
      ops.push(match base.and_then(|base| Some((base, future(base)?))) {
         Some((base, by)) => step.op.rebased(base, FUTURE, by),
         None => step.op,
      });
      for (slot, held) in spilled.into_iter().flatten() {
         match held {
            Some(by) => spills.insert(slot, by),
            None => spills.remove(&slot),
         };
      }
   });
   ops
}

fn writes(ops: &[Op], bytes: std::ops::Range<isize>) -> bool {
   ops.iter().any(|op| {
      let (offset, size) = match *op {
         Op::Store {
            base: FUTURE,
            offset,
            size,
            ..
         } => (offset, isize::from(size)),
         Op::StorePair {
            base: FUTURE,
            offset,
            size,
            ..
         } => (offset, 2 * isize::from(size)),
         _ => return false,
      };
      offset < bytes.end && bytes.start < offset + size
   })
}

const PANE_REACTIONS: &str = "chat/pane_reactions.rs";
const BURST_COLORS: &str = "burst_colors.rs";
const ENTRY_ARGS: usize = 8;
const CHECK_MOST: usize = 0x100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BurstEntry {
   pub entry:       usize,
   pub has_reacted: usize,
}

pub fn burst_entry(ix: &Index<'_>, polls: &[ReactionPoll]) -> Found<BurstEntry> {
   let colors = ix.source(BURST_COLORS);
   let pane = ix.source(PANE_REACTIONS);
   let mut entries = pane
      .iter()
      .filter(|func| {
         func
            .calls()
            .iter()
            .any(|&callee| colors.iter().any(|fetch| fetch.start == callee))
      })
      .filter(|func| {
         crate::locate::stack_arity(ix, func).map_or_else(
            || ix.isa.arg(ENTRY_ARGS - 1).is_some(),
            |args| args == ENTRY_ARGS,
         )
      })
      .map(|func| func.start)
      .collect::<Vec<_>>();
   entries.sort_unstable();
   entries.dedup();
   let entry = crate::one("pane reaction entry", &entries)?;

   let mut queries = Vec::new();
   let mut checks = Vec::new();
   for poll in polls {
      let poll = ix.func(poll.poll)?;
      for check in poll.calls() {
         if let Ok(func) = ix.func(check) {
            queries.extend(func.calls());
         }
      }
      let tasks = poll
         .callers()
         .filter(|task| pane.iter().any(|func| func.start == task.start));
      for task in tasks.iter() {
         checks.extend(task.calls().into_iter().filter(|&callee| {
            callee != poll.start
               && ix.func(callee).is_ok_and(|func| {
                  func.end - func.start <= CHECK_MOST
                     && reads_burst_arg(ix, &func.steps())
                     && func.calls().iter().any(|query| queries.contains(query))
               })
         }));
      }
   }
   checks.sort_unstable();
   checks.dedup();
   let has_reacted = crate::one("has-reacted check", &checks)?;
   Ok(BurstEntry { entry, has_reacted })
}

fn reads_burst_arg(ix: &Index<'_>, steps: &[Step]) -> bool {
   let Some(args) = ix.isa.arg(1) else {
      return false;
   };
   let word_at = |at: isize| {
      steps.iter().find_map(|step| {
         match step.op {
            Op::Load {
               reg,
               base,
               offset,
               size: 8,
            } if base == args && offset == at => Some(reg),
            Op::LoadPair {
               regs,
               base,
               offset,
               size: 8,
            } if base == args && (offset == at || offset + 8 == at) => {
               Some(regs[usize::from(offset != at)])
            },
            _ => None,
         }
      })
   };
   let (Some(_), Some(_), Some(burst)) = (word_at(0), word_at(8), word_at(0x18)) else {
      return false;
   };
   steps
      .iter()
      .any(|step| matches!(step.op, Op::Load { base, offset: 0, size: 1, .. } if base == burst))
}
