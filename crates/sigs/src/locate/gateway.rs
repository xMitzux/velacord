use std::collections::HashMap;

use crate::{
   Found,
   index::{
      Func,
      Index,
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
      entry_hookable,
      regs_of,
   },
   one,
};

const ADOPT_ANCHOR: &[u8] = b"gateway connect adopted the early socket";
const START_SEND_PANIC: &[u8] = b"assertion failed: this.state.is_none()";
const DISPATCH_OBSERVER_PANIC: &[u8] = b"dispatch observer panicked";
const START_SEND_SLOT: usize = 32;
const OBSERVERS_PTR: isize = 0x10;
const OBSERVERS_LEN: isize = 0x18;
const REGISTER_HEAD: usize = 24;
const VTABLE_REACH: usize = 16;
const MIN_OBSERVERS: usize = 10;
pub const ON_DISPATCH_SLOT: usize = 0x20;

pub const WS_MESSAGE_TEXT_TAG: u64 = 2;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GatewaySend {
   pub start_send_slots: Vec<usize>,
   pub start_send_fn:    usize,
   pub ok_tag:           u64,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct DispatchObservers {
   pub register: usize,
   pub lock:     isize,
}

pub fn dispatch_observers(ix: &Index<'_>) -> Found<DispatchObservers> {
   let anchors = ix
      .text(DISPATCH_OBSERVER_PANIC)
      .into_iter()
      .filter(|&addr| {
         ix.image
            .read(addr + DISPATCH_OBSERVER_PANIC.len(), 1)
            .is_some_and(|next| next[0] != b' ')
      })
      .collect::<Vec<usize>>();
   let anchor = one("dispatch observer panicked anchor", &anchors)?;
   let fan_outs = ix.loaders(anchor..anchor + 1);
   let mut locks = fan_outs
      .iter()
      .flat_map(|func| list_locks(&func.steps()))
      .collect::<Vec<isize>>();
   if locks.is_empty() {
      let starts = fan_outs.iter().map(|func| func.start).collect::<Vec<usize>>();
      let callers = fan_outs
         .iter()
         .flat_map(|func| func.callers().into_iter().collect::<Vec<_>>())
         .map(|caller| caller.steps())
         .collect::<Vec<_>>();
      locks = callers
         .iter()
         .filter_map(|steps| {
            let call = steps
               .iter()
               .rposition(|step| matches!(step.op, Op::Call(to) if starts.contains(&to)))?;
            Some(list_locks(&steps[..call]))
         })
         .flatten()
         .collect();
      if locks.is_empty() {
         locks = callers.iter().flat_map(|steps| list_locks(steps)).collect();
      }
   }
   locks.sort_unstable();
   locks.dedup();
   let touches = |step: &Step| {
      match step.op {
         Op::Offset { offset, .. } | Op::Load { offset, .. } => locks.binary_search(&offset).ok(),
         Op::Imm { value, .. } => {
            isize::try_from(value)
               .ok()
               .and_then(|value| locks.binary_search(&value).ok())
         },
         _ => None,
      }
   };
   let found = ix
      .heads(REGISTER_HEAD, |head| {
         head.iter().any(|step| touches(step).is_some())
      })
      .into_iter()
      .filter_map(|func| {
         let steps = func.steps();
         let lock = locks[steps.iter().find_map(touches)?];
         let pushes = steps.iter().any(|step| {
            matches!(step.op, Op::Store { base, offset, size: 8, .. }
               if base != ix.isa.sp() && offset == lock + OBSERVERS_LEN)
         });
         (pushes && vtables_passed(ix, &func) >= MIN_OBSERVERS).then_some((func.start, lock))
      })
      .collect::<Vec<(usize, isize)>>();
   let found = found
      .iter()
      .copied()
      .filter(|&(_, lock)| found.iter().filter(|other| other.1 == lock).count() == 1)
      .collect::<Vec<(usize, isize)>>();
   let found = if found.is_empty() { chained_registers(ix) } else { found };
   let (register, lock) = one("dispatch observer registration", &found)?;
   entry_hookable(ix, register)?;
   Ok(DispatchObservers { register, lock })
}

fn chained_registers(ix: &Index<'_>) -> Vec<(usize, isize)> {
   let mut found = ix
      .heads(REGISTER_HEAD, |head| {
         head.iter().any(|step| matches!(step.op, Op::Atomic { .. }))
      })
      .into_iter()
      .filter_map(|func| {
         let lock = chained_lock(ix, &func.steps())?;
         (vtables_passed(ix, &func) >= MIN_OBSERVERS).then_some((func.start, lock))
      })
      .collect::<Vec<(usize, isize)>>();
   found.sort_unstable();
   found.dedup();
   found
}

fn chained_lock(ix: &Index<'_>, steps: &[Step]) -> Option<isize> {
   let client = ix.isa.arg(0)?;
   let mut at: HashMap<Reg, isize> = HashMap::new();
   let mut locks = Vec::new();
   let mut stores = Vec::new();
   let mut loaded = false;
   for step in steps {
      let placed = match step.op {
         Op::Load {
            reg,
            base,
            offset: 0,
            size: 8,
         } if base == client && !loaded => {
            loaded = true;
            Some((reg, 0))
         },
         Op::Offset { reg, base, offset } if reg != ix.isa.sp() => {
            at.get(&base).map(|&from| (reg, from + offset))
         },
         Op::Atomic { base, offset, .. } => {
            locks.extend(at.get(&base).map(|&from| from + offset));
            None
         },
         Op::Store {
            base,
            offset,
            size: 8,
            ..
         } if base != ix.isa.sp() => {
            stores.extend(at.get(&base).map(|&from| from + offset));
            None
         },
         _ => None,
      };
      at.retain(|&reg, _| step.writes & (1_u32 << reg) == 0);
      if let Some((reg, offset)) = placed {
         at.insert(reg, offset);
      }
   }
   locks.sort_unstable();
   locks.dedup();
   let [lock] = locks[..] else {
      return None;
   };
   (lock > 0 && stores.contains(&(lock + OBSERVERS_LEN))).then_some(lock)
}

fn vtables_passed(ix: &Index<'_>, func: &Func<'_>) -> usize {
   let Some(vtable_arg) = ix.isa.arg(2) else {
      return 0;
   };
   let mut vtables = func
      .flat_call_sites()
      .into_iter()
      .filter_map(|site| {
         let steps = ix.function(site)?.steps();
         let at = steps.iter().position(|step| step.at == site)?;
         steps[at.saturating_sub(VTABLE_REACH)..at]
            .iter()
            .rev()
            .find_map(|step| {
               match step.op {
                  Op::Addr { reg, target } if reg == vtable_arg => Some(target),
                  _ => None,
               }
            })
      })
      .collect::<Vec<usize>>();
   vtables.sort_unstable();
   vtables.dedup();
   vtables.len()
}

fn list_locks(steps: &[Step]) -> Vec<isize> {
   steps
      .windows(2)
      .enumerate()
      .filter_map(|(at, pair)| {
         let (
            Op::Load {
               reg,
               base,
               offset: ptr,
               size: 8,
            },
            Op::Load {
               base: len_base,
               offset: len,
               size: 8,
               ..
            },
         ) = (pair[0].op, pair[1].op)
         else {
            return None;
         };
         let lock = ptr - OBSERVERS_PTR;
         (reg != base && base == len_base && len == lock + OBSERVERS_LEN && lock > 0)
            .then_some(lock)
            .filter(|&lock| {
               steps[..at].iter().any(|step| {
                  matches!(step.op, Op::Offset { offset, .. } | Op::Load { offset, .. } if offset == lock)
               })
            })
      })
      .collect()
}

pub fn send(ix: &Index<'_>) -> Found<GatewaySend> {
   let (vtable, start_send_fn, ok_tag) = sink(ix)?;
   let mut start_send_slots = ix
      .image
      .pointers_to(start_send_fn)
      .into_iter()
      .filter(|&slot| {
         slot
            .checked_sub(START_SEND_SLOT)
            .and_then(|table| start_send(ix, table))
            == Some(start_send_fn)
      })
      .collect::<Vec<_>>();
   start_send_slots.push(vtable + START_SEND_SLOT);
   start_send_slots.sort_unstable();
   start_send_slots.dedup();
   Ok(GatewaySend {
      start_send_slots,
      start_send_fn,
      ok_tag,
   })
}

fn sink(ix: &Index<'_>) -> Found<(usize, usize, u64)> {
   if ix.image.pointer_width != 8 {
      return Err("not a 64-bit image".to_owned());
   }
   let anchor = one("gateway adopt anchor", &ix.text(ADOPT_ANCHOR))?;
   let opens = ix.loaders(anchor..anchor + 1);
   if opens.is_empty() {
      return Err("gateway adopt anchor is never loaded".to_owned());
   }
   let panics = ix.text(START_SEND_PANIC);
   if panics.is_empty() {
      return Err("start_send panic string not found".to_owned());
   }

   let mut matches = opens
      .iter()
      .flat_map(Func::steps)
      .filter_map(|step| {
         let Op::Addr { target: vtable, .. } = step.op else {
            return None;
         };
         let start_send = start_send(ix, vtable)?;
         let steps = ix.func(start_send).ok()?.steps();
         steps
            .iter()
            .any(|step| matches!(step.op, Op::Addr { target, .. } if panics.contains(&target)))
            .then_some(())?;
         Some((vtable, start_send, ok_tag(ix, &steps)?))
      })
      .collect::<Vec<_>>();
   matches.sort_unstable();
   matches.dedup_by_key(|&mut (_, start_send, _)| start_send);
   one("SocketSink vtable", &matches)
}

fn ok_tag(ix: &Index<'_>, steps: &[Step]) -> Option<u64> {
   let regs = regs_of(ix, steps);
   let mut index = 0;
   let mut tag = None;
   flow::follow(ix.isa, steps, ix.isa.sret(), |step, holds| {
      let before = &regs[index];
      index += 1;
      let Op::Store {
         value,
         base,
         offset: 0,
         size: 8,
      } = step.op
      else {
         return;
      };
      let value = match value {
         Value::Imm(value) => Val::Imm(value),
         Value::Reg(reg) => before[usize::from(reg)],
      };
      if let Val::Imm(found @ (0xFFFF_FFFF_FFFF_FFFE | 0xFFFF_FFFF_FFFF_FFFF)) = value
         && holds(base)
      {
         tag.get_or_insert(found);
      }
   });
   tag
}

fn vtable_words<const N: usize>(ix: &Index<'_>, vtable: usize) -> Option<[usize; N]> {
   if !vtable.is_multiple_of(8) {
      return None;
   }
   let mut words = [0; N];
   for (slot, word) in words.iter_mut().enumerate() {
      *word = ix.image.read_usize(vtable.checked_add(slot * 8)?)?;
   }
   let [_, size, align, ..] = words[..] else {
      return None;
   };
   ((0x20..=0x2000).contains(&size) && align.is_power_of_two() && align <= 64).then_some(words)
}

fn start_send(ix: &Index<'_>, vtable: usize) -> Option<usize> {
   let [
      drop_fn,
      _,
      _,
      poll_ready,
      start_send,
      poll_flush,
      poll_close,
   ] = vtable_words::<7>(ix, vtable)?;
   [drop_fn, poll_ready, start_send, poll_flush, poll_close]
      .into_iter()
      .all(|func| ix.image.is_function(func))
      .then_some(start_send)
}
