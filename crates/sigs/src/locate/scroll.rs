use std::collections::HashMap;

use super::selectable::{
   accesses,
   allocations,
   holders,
};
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
   locate::x86_frame,
};

const SOURCE: &str = "elements/div.rs";

const SHORT: usize = 0x100;

const LISTENERS: std::ops::Range<isize> = 0x40..0x4000;

const BORROW_REACH: usize = 8;

const CLAIM_REACH: usize = 16;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ScrollHandle {
   pub new:           usize,
   pub set_offset:    usize,
   pub borrow:        usize,
   pub offset:        usize,
   pub point:         usize,
   pub bounds:        usize,
   pub max_offset:    usize,
   pub tracked:       usize,
   pub scroll_offset: usize,
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum VecPush {
   Call(usize),
   Grow(usize),
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct MouseMove {
   pub listeners:      usize,
   pub push:           VecPush,
   pub position:       usize,
   pub pressed_button: usize,
   pub left:           Option<u8>,
   pub hitbox_bounds:  usize,
}

fn arg(ix: &Index<'_>, index: usize) -> Found<Reg> {
   ix.isa
      .arg(index)
      .ok_or_else(|| format!("no argument register {index}"))
}

fn x86(ix: &Index<'_>) -> Found<()> {
   if matches!(ix.isa, Isa::X86_64 { .. }) {
      Ok(())
   } else {
      Err("scrolling reads x86-64 copies only".to_owned())
   }
}

pub fn scroll_handle(ix: &Index<'_>) -> Found<ScrollHandle> {
   x86(ix)?;
   let source = ix.source(SOURCE);
   let clamps = source
      .iter()
      .filter_map(|func| clamp_layout(ix, func))
      .collect::<Vec<Clamp>>();
   let [clamp] = clamps[..] else {
      return Err(format!(
         "clamp_scroll_position matched {} times",
         clamps.len()
      ));
   };
   let setters = source
      .iter()
      .filter(|func| func.size() <= SHORT)
      .filter_map(|func| setter_layout(ix, func, clamp.borrow).map(|found| (func.start, found)))
      .collect::<Vec<(usize, (usize, usize))>>();
   let [(set_offset, (offset, point))] = setters[..] else {
      return Err(format!(
         "ScrollHandle::set_offset matched {} times",
         setters.len()
      ));
   };
   let new = handle_new(ix, offset)?;
   Ok(ScrollHandle {
      new,
      set_offset,
      borrow: clamp.borrow,
      offset,
      point,
      bounds: clamp.bounds,
      max_offset: clamp.max_offset,
      tracked: clamp.tracked,
      scroll_offset: clamp.scroll_offset,
   })
}

#[derive(Clone, Copy)]
struct Clamp {
   tracked:       usize,
   scroll_offset: usize,
   borrow:        usize,
   bounds:        usize,
   max_offset:    usize,
}

fn clamp_layout(ix: &Index<'_>, func: &Func<'_>) -> Option<Clamp> {
   let this = ix.isa.arg(0)?;
   let steps = func.steps();
   let masks = holders(ix.isa, &steps, this);
   let loads = steps
      .iter()
      .zip(&masks)
      .enumerate()
      .filter_map(|(at, (step, mask))| {
         match step.op {
            Op::Load {
               reg,
               base,
               offset,
               size: 8,
            } if mask & 1 << base != 0 && LISTENERS.contains(&offset) => Some((at, reg, offset)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let (handle_at, handle, tracked, borrow) = loads.iter().find_map(|&(at, reg, offset)| {
      borrows_mut(&steps[at + 1..], reg).map(|flag| (at, reg, offset, flag))
   })?;
   let scroll_offset = loads
      .iter()
      .find(|&&(at, _, offset)| at < handle_at && offset != tracked)?
      .2;
   let mut writes = biased_writes(ix, &steps[handle_at..], handle);
   let paired = writes
      .iter()
      .filter(|low| {
         low.size == 4
            && low.vector
            && writes
               .iter()
               .any(|high| high.at == low.at + 4 && high.size == 4 && high.vector)
      })
      .map(|low| {
         Write {
            at:     low.at,
            size:   8,
            vector: true,
         }
      })
      .collect::<Vec<Write>>();
   writes.extend(paired);
   let sized = |size: usize, vector: bool| {
      let mut found = writes
         .iter()
         .filter(|write| write.size == size && write.at != borrow && (write.vector || !vector))
         .map(|write| write.at)
         .collect::<Vec<isize>>();
      found.dedup();
      match found[..] {
         [only] => usize::try_from(only).ok(),
         _ => None,
      }
   };
   Some(Clamp {
      tracked:       usize::try_from(tracked).ok()?,
      scroll_offset: usize::try_from(scroll_offset).ok()?,
      borrow:        usize::try_from(borrow).ok()?,
      bounds:        sized(16, false)?,
      max_offset:    sized(8, true)?,
   })
}

fn borrows_mut(steps: &[Step], reg: Reg) -> Option<isize> {
   steps
      .iter()
      .take(BORROW_REACH)
      .enumerate()
      .find_map(|(at, step)| {
         let Op::CmpMem {
            base,
            offset,
            size: 8,
            value: 0,
         } = step.op
         else {
            return None;
         };
         (base == reg
            && steps[at + 1..].iter().take(CLAIM_REACH).any(|next| {
               next.op
                  == Op::Store {
                     value: Value::Imm(u64::MAX),
                     base: reg,
                     offset,
                     size: 8,
                  }
            }))
         .then_some(offset)
      })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Write {
   at:     isize,
   size:   usize,
   vector: bool,
}

fn from_vector(ix: &Index<'_>, step: &Step) -> bool {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      OpKind,
   };
   ix.image
      .read(step.at, usize::from(step.len))
      .is_some_and(|code| {
         let insn = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
         (0..insn.op_count())
            .any(|op| insn.op_kind(op) == OpKind::Register && insn.op_register(op).is_xmm())
      })
}

fn biased_writes(ix: &Index<'_>, steps: &[Step], base: Reg) -> Vec<Write> {
   let mut bias = HashMap::from([(base, 0_isize)]);
   let mut spills = HashMap::<(Reg, isize), isize>::new();
   let mut writes = Vec::new();
   let mut half = None;
   for step in steps {
      let vector = from_vector(ix, step);
      let here = accesses(ix, step)
         .into_iter()
         .filter_map(|access| {
            let at = bias.get(&access.base)?;
            access.write.then_some(Write {
               at: at + access.offset,
               size: access.size,
               vector,
            })
         })
         .collect::<Vec<Write>>();
      match (half, &here[..]) {
         (
            Some(low),
            &[
               Write {
                  at: high, size: 8, ..
               },
            ],
         ) if high == low + 8 => {
            writes.pop();
            writes.push(Write {
               at: low,
               size: 16,
               vector,
            });
            half = None;
         },
         (_, &[Write { at, size: 8, .. }]) => {
            writes.extend(here);
            half = Some(at);
         },
         _ => {
            writes.extend(here);
            half = None;
         },
      }
      match step.op {
         Op::Offset {
            reg,
            base: from,
            offset,
         } => {
            if let Some(&at) = bias.get(&from) {
               bias.insert(reg, at + offset);
            }
         },
         Op::Move { dst, src } => {
            if let Some(&at) = bias.get(&src) {
               bias.insert(dst, at);
            }
         },
         Op::Store {
            value: Value::Reg(value),
            base: slot,
            offset,
            size: 8,
         } if slot == ix.isa.sp() => {
            if let Some(&at) = bias.get(&value) {
               spills.insert((slot, offset), at);
            }
         },
         Op::Load {
            reg,
            base: slot,
            offset,
            size: 8,
         } => {
            if let Some(&at) = spills.get(&(slot, offset)) {
               bias.insert(reg, at);
            }
         },
         _ => {},
      }
   }
   writes.sort_unstable();
   writes.dedup();
   writes
}

fn setter_layout(ix: &Index<'_>, func: &Func<'_>, borrow: usize) -> Option<(usize, usize)> {
   let this = ix.isa.arg(0)?;
   let borrow = isize::try_from(borrow).ok()?;
   let steps = func.steps();
   let masks = holders(ix.isa, &steps, this);
   let handle = steps.iter().zip(&masks).find_map(|(step, mask)| {
      match step.op {
         Op::Load {
            reg,
            base,
            offset: 0,
            size: 8,
         } if mask & 1 << base != 0 => Some(reg),
         _ => None,
      }
   })?;
   let (at, cell, field) = steps.iter().enumerate().find_map(|(at, step)| {
      match step.op {
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } if base == handle && offset > borrow => Some((at, reg, offset)),
         _ => None,
      }
   })?;
   let tail = &steps[at + 1..];
   let unborrowed = Op::CmpMem {
      base:   cell,
      offset: borrow,
      size:   8,
      value:  0,
   };
   if !tail
      .iter()
      .take(BORROW_REACH)
      .any(|step| step.op == unborrowed)
   {
      return None;
   }
   let mut floats = biased_writes(ix, tail, cell)
      .into_iter()
      .filter(|write| write.size == 4 && write.at != borrow)
      .map(|write| write.at)
      .collect::<Vec<isize>>();
   floats.dedup();
   let [x, y] = floats[..] else {
      return None;
   };
   (y == x + 4).then_some((usize::try_from(field).ok()?, usize::try_from(x).ok()?))
}

fn handle_new(ix: &Index<'_>, offset: usize) -> Found<usize> {
   const HEAD: usize = 12;
   let offset = isize::try_from(offset).map_err(|err| err.to_string())?;
   let align = arg(ix, 1)?;
   let found = ix
      .heads(HEAD, |head| {
         head
            .iter()
            .any(|step| matches!(step.op, Op::Imm { reg, value: 8 } if reg == align))
      })
      .filter(|func| func.size() <= SHORT * 4 && allocations(ix, func) >= 3)
      .filter(|func| {
         let steps = func.steps();
         if reads_args(ix, &steps) {
            return false;
         }
         stores_rc(ix, &steps, offset)
      })
      .iter()
      .map(|func| func.start)
      .collect::<Vec<usize>>();
   crate::one("ScrollHandle::new", &found)
}

fn stores_rc(ix: &Index<'_>, steps: &[Step], field: isize) -> bool {
   let ret = ix.isa.ret();
   steps
      .iter()
      .enumerate()
      .filter(|(_, step)| matches!(step.op, Op::Call(_)))
      .any(|(at, _)| {
         let tail = &steps[at + 1..];
         let held = holders(ix.isa, tail, ret);
         let marks = |want: &dyn Fn(&Op, u32) -> bool| {
            tail
               .iter()
               .zip(&held)
               .any(|(step, &mask)| want(&step.op, mask))
         };
         marks(&|op, mask| {
            matches!(*op, Op::Store { value: Value::Imm(1), base, offset: 0, size: 8 }
               if mask & 1 << base != 0)
         }) && marks(&|op, mask| {
            matches!(*op, Op::Store { value: Value::Reg(value), offset, size: 8, .. }
               if offset == field && mask & 1 << value != 0)
         })
      })
}

fn reads_args(ix: &Index<'_>, steps: &[Step]) -> bool {
   let args = (0..4)
      .filter_map(|index| ix.isa.arg(index))
      .collect::<Vec<Reg>>();
   steps
      .iter()
      .take_while(|step| !matches!(step.op, Op::Call(_)))
      .any(|step| {
         match step.op {
            Op::Move { src, .. } => args.contains(&src),
            Op::Load { base, .. } | Op::Offset { base, .. } => args.contains(&base),
            Op::Store { value, base, .. } => {
               args.contains(&base) || matches!(value, Value::Reg(reg) if args.contains(&reg))
            },
            _ => false,
         }
      })
}

#[derive(Clone, Copy)]
struct Pushed {
   push:      usize,
   listeners: isize,
   wrapper:   usize,
}

pub fn mouse_move(ix: &Index<'_>) -> Found<MouseMove> {
   const HEAD: usize = 8;
   const CALL_SLOT: usize = 5;
   x86(ix)?;
   let (vec, vtable) = (arg(ix, 0)?, arg(ix, 2)?);
   let width = ix.image.pointer_width;
   let opens = |step: &Step| {
      matches!(step.op, Op::Offset { reg, base, offset }
         if reg == vec && base == vec && LISTENERS.contains(&offset))
   };
   let pushes = ix
      .heads(HEAD, |head| {
         head[x86_frame(ix, head)..].iter().take(2).any(opens)
      })
      .into_iter()
      .filter_map(|func| {
         let head = func.head(HEAD);
         let listeners = head.iter().find_map(|step| {
            match step.op {
               Op::Offset { reg, base, offset } if reg == vec && base == vec => Some(offset),
               _ => None,
            }
         })?;
         let table = head.iter().find_map(|step| {
            match step.op {
               Op::Addr { reg, target } if reg == vtable => Some(target),
               _ => None,
            }
         })?;
         let push = head.iter().find_map(|step| {
            match step.op {
               Op::Jump(target) | Op::Call(target) => Some(target),
               _ => None,
            }
         })?;
         let wrapper = ix
            .image
            .read_usize(table + CALL_SLOT * width)
            .filter(|&wrapper| ix.image.is_code(wrapper))?;
         Some(Pushed {
            push,
            listeners,
            wrapper,
         })
      })
      .collect::<Vec<Pushed>>();
   let mut drags = pushes
      .iter()
      .filter_map(|found| {
         let wrapper = ix.func(found.wrapper).ok()?;
         drag_wrapper(ix, &wrapper).map(|layout| (found.listeners, layout))
      })
      .collect::<Vec<(isize, (usize, usize, usize))>>();
   drags.sort_unstable();
   drags.dedup();
   if drags.is_empty() {
      return inlined_move(ix);
   }
   let [(listeners, (hitbox_bounds, position, pressed_button))] = drags[..] else {
      return Err(format!("on_drag_move wrappers disagree: {drags:x?}"));
   };
   let mut counts = HashMap::<usize, usize>::new();
   for found in pushes.iter().filter(|found| found.listeners == listeners) {
      *counts.entry(found.push).or_default() += 1;
   }
   let push = counts
      .into_iter()
      .max_by_key(|&(push, count)| (count, std::cmp::Reverse(push)))
      .map(|(push, _)| push)
      .ok_or("no mouse-move listener push")?;
   let mut wrappers = pushed_wrappers(ix, push, listeners);
   wrappers.extend(
      pushes
         .iter()
         .filter(|found| found.listeners == listeners)
         .map(|found| found.wrapper),
   );
   wrappers.sort_unstable();
   wrappers.dedup();
   let mut left = left_button(ix, &wrappers, pressed_button)?;
   if left.is_none() {
      let mut copied = push_copies(ix, push)
         .into_iter()
         .flat_map(|copy| pushed_wrappers(ix, copy, listeners))
         .collect::<Vec<usize>>();
      copied.sort_unstable();
      copied.dedup();
      left = left_button(ix, &copied, pressed_button)?;
   }
   Ok(MouseMove {
      listeners: usize::try_from(listeners).map_err(|err| err.to_string())?,
      push: VecPush::Call(push),
      position,
      pressed_button,
      left,
      hitbox_bounds,
   })
}

fn inlined_move(ix: &Index<'_>) -> Found<MouseMove> {
   const HEAD: usize = 48;
   const CALL_SLOT: usize = 5;
   let vec = arg(ix, 0)?;
   let grows = |steps: &[Step]| {
      steps.windows(2).enumerate().find_map(|(at, pair)| {
         let (
            Op::Offset {
               reg,
               base,
               offset: listeners,
            },
            Op::Call(grow),
         ) = (pair[0].op, pair[1].op)
         else {
            return None;
         };
         (reg == vec
            && base != vec
            && LISTENERS.contains(&listeners)
            && steps[..at].iter().any(|step| {
               matches!(step.op, Op::Load { base: from, offset, size: 8, .. }
                  if from == base && offset == listeners + 16)
            }))
         .then_some((listeners, grow))
      })
   };
   let width = ix.image.pointer_width;
   let mut drags = Vec::new();
   let mut others = Vec::new();
   for func in ix
      .heads(HEAD, |head| {
         head.iter().any(|step| matches!(step.op, Op::Addr { .. })) && grows(head).is_some()
      })
      .iter()
   {
      let head = func.head(HEAD);
      let Some((listeners, grow)) = grows(&head) else {
         continue;
      };
      let wrappers = head.iter().filter_map(|step| {
         let Op::Addr { target, .. } = step.op else {
            return None;
         };
         let wrapper = ix
            .image
            .read_usize(target + CALL_SLOT * width)
            .filter(|&wrapper| ix.image.is_code(wrapper))?;
         ix.func(wrapper).ok()
      });
      for wrapper in wrappers {
         match drag_wrapper(ix, &wrapper) {
            Some(layout) => drags.push((listeners, grow, layout, wrapper.start)),
            None => others.push((listeners, wrapper.start)),
         }
      }
   }
   let mut layouts = drags
      .iter()
      .map(|&(listeners, grow, layout, _)| (listeners, grow, layout))
      .collect::<Vec<_>>();
   layouts.sort_unstable();
   layouts.dedup();
   let [(listeners, grow, (hitbox_bounds, position, pressed_button))] = layouts[..] else {
      return Err(format!(
         "inlined on_drag_move wrappers disagree: {layouts:x?}"
      ));
   };
   let mut wrappers = drags
      .into_iter()
      .map(|(.., wrapper)| wrapper)
      .chain(
         others
            .into_iter()
            .filter(|&(field, _)| field == listeners)
            .map(|(_, wrapper)| wrapper),
      )
      .collect::<Vec<usize>>();
   wrappers.sort_unstable();
   wrappers.dedup();
   Ok(MouseMove {
      listeners: usize::try_from(listeners).map_err(|err| err.to_string())?,
      push: pair_push(ix, grow)
         .ok_or_else(|| format!("{grow:#x} grows no list of pointer pairs"))?,
      position,
      pressed_button,
      left: left_button(ix, &wrappers, pressed_button)?,
      hitbox_bounds,
   })
}

pub(crate) fn pair_push(ix: &Index<'_>, grow: usize) -> Option<VecPush> {
   const HEAD: usize = 24;
   const PAIR: u64 = 16;
   let vec = ix.isa.arg(0)?;
   let shared = ix
      .func(grow)
      .ok()?
      .callers()
      .filter(|func| func.size() <= SHORT && pushes_pair(ix, func, grow))
      .iter()
      .map(|func| func.start)
      .min();
   shared
      .or_else(|| {
         ix.heads(HEAD, |head| {
            let grows = head.iter().find_map(|step| {
               match step.op {
                  Op::Call(grow) => Some(grow),
                  _ => None,
               }
            });
            grows.is_some()
               && head.iter().any(|step| {
                  matches!(step.op, Op::Load { base, offset: 16, size: 8, .. } if base != ix.isa.sp())
               })
         })
         .filter(|func| {
            func.size() <= SHORT
               && matches!(func.calls()[..], [other] if grows_elements(ix, other, vec, PAIR)
                  && pushes_pair(ix, func, other))
         })
         .iter()
         .map(|func| func.start)
         .min()
      })
      .map(VecPush::Call)
      .or_else(|| grows_elements(ix, grow, vec, PAIR).then_some(VecPush::Grow(grow)))
}

pub(super) fn grows_elements(ix: &Index<'_>, grow: usize, vec: Reg, element: u64) -> bool {
   const HEAD: usize = 40;
   let Some(func) = ix.func(grow).ok().filter(|func| func.size() <= SHORT) else {
      return false;
   };
   let head = func.head(HEAD);
   let holds = holders(ix.isa, &head, vec);
   let reads_capacity = head.iter().zip(&holds).any(|(step, mask)| {
      matches!(step.op, Op::Load { base, offset: 0, size: 8, .. } if mask & 1 << base != 0)
   });
   let sets = |wanted: u64| {
      head.iter().any(|step| {
         matches!(step.op, Op::Imm { value, .. } | Op::Store { value: Value::Imm(value), .. }
            if value == wanted)
      })
   };
   reads_capacity && sets(8) && sets(element)
}

fn pushes_pair(ix: &Index<'_>, func: &Func<'_>, grow: usize) -> bool {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
      Register,
   };
   let (Some(vec), Some(data), Some(vtable)) = (ix.isa.arg(0), ix.isa.arg(1), ix.isa.arg(2)) else {
      return false;
   };
   let steps = func.steps();
   let frame = super::message::frame(ix, &steps);
   let branches = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Branch(target) | Op::Jump(target) => Some((at, target)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let called = steps.iter().position(|step| step.op == Op::Call(grow));
   let (&[(full, target)], Some(called)) = (branches.as_slice(), called) else {
      return false;
   };
   let resumes = steps[called + 1..]
      .iter()
      .take(2)
      .any(|step| step.at == target);
   if func.calls() != [grow] || full > called || !resumes {
      return false;
   }
   let [vecs, datas, vtables] = [vec, data, vtable].map(|entry| holders(ix.isa, &steps, entry));
   let (mut buffer, mut count, mut scaled) = (0_u32, 0_u32, 0_u32);
   let mut seen = [false; 3];
   for (at, step) in steps.iter().enumerate() {
      let Some(insn) = ix
         .image
         .read(step.at, usize::from(step.len))
         .map(|code| Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode())
      else {
         return false;
      };
      let writes = insn.op_count() > 0
         && insn.op0_kind() == OpKind::Memory
         && !matches!(
            insn.mnemonic(),
            Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push
         );
      let base = insn.memory_base();
      if writes && !(base.is_gpr64() && frame.contains(&u8::try_from(base.number()).unwrap_or(0))) {
         let held = |masks: &[u32]| {
            insn.op1_kind() == OpKind::Register
               && insn.op1_register().is_gpr64()
               && masks[at] & 1 << insn.op1_register().number() != 0
         };
         let pair = base.is_gpr64()
            && insn.memory_index().is_gpr64()
            && insn.memory_index_scale() == 1
            && [(base, insn.memory_index()), (insn.memory_index(), base)]
               .into_iter()
               .any(|(pointer, index)| {
                  buffer & 1 << pointer.number() != 0 && scaled & 1 << index.number() != 0
               });
         match insn.memory_displacement64() {
            0 if pair && !seen[0] && held(&datas) => seen[0] = true,
            8 if pair && !seen[1] && held(&vtables) => seen[1] = true,
            16 if !seen[2]
               && insn.memory_index() == Register::None
               && base.is_gpr64()
               && vecs[at] & 1 << base.number() != 0 =>
            {
               seen[2] = true;
            },
            _ => return false,
         }
      }
      let (counted, shifted) = match step.op {
         Op::Move { src, .. } => (count & 1 << src != 0, scaled & 1 << src != 0),
         _ => (false, false),
      };
      let grown = insn.op0_kind() == OpKind::Register
         && insn.op0_register().is_gpr64()
         && insn.mnemonic() == Mnemonic::Shl
         && insn.op1_kind() == OpKind::Immediate8
         && insn.immediate8() == 4
         && count & 1 << insn.op0_register().number() != 0;
      for held in [&mut buffer, &mut count, &mut scaled] {
         *held &= !step.writes;
         if matches!(step.op, Op::Call(_)) {
            *held &= !ix.isa.caller_saved();
         }
      }
      match step.op {
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } if vecs[at] & 1 << base != 0 => {
            match offset {
               8 => buffer |= 1 << reg,
               16 => count |= 1 << reg,
               _ => {},
            }
         },
         Op::Move { dst, .. } if counted => count |= 1 << dst,
         Op::Move { dst, .. } if shifted => scaled |= 1 << dst,
         _ if grown => scaled |= 1 << insn.op0_register().number(),
         _ => {},
      }
   }
   seen == [true; 3]
}

fn drag_wrapper(ix: &Index<'_>, wrapper: &Func<'_>) -> Option<(usize, usize, usize)> {
   const GETTER: usize = 0x20;
   let (event, hitbox, first) = (ix.isa.arg(1)?, ix.isa.arg(3)?, ix.isa.arg(0)?);
   let steps = wrapper.steps();
   let hitboxes = holders(ix.isa, &steps, hitbox);
   let events = holders(ix.isa, &steps, event);
   let mut bounds = Vec::new();
   let mut bytes = Vec::new();
   let mut floats = Vec::new();
   let mut half = None;
   for ((step, hitboxes), events) in steps.iter().zip(hitboxes).zip(events) {
      let low = half.take();
      for access in accesses(ix, step)
         .into_iter()
         .filter(|access| !access.write)
      {
         let Ok(at) = usize::try_from(access.offset) else {
            continue;
         };
         let hitbox = hitboxes & 1 << access.base != 0;
         if hitbox && access.size == 16 {
            bounds.push(at);
         } else if hitbox && access.size == 8 {
            match low {
               Some(low) if low + 8 == at => bounds.push(low),
               _ => half = Some(at),
            }
         } else if events & 1 << access.base != 0 {
            match access.size {
               1 => bytes.push(at),
               4 | 8 => floats.push(at),
               _ => {},
            }
         }
      }
      if let Op::Call(callee) = step.op
         && events & 1 << first != 0
         && let Ok(getter) = ix.func(callee)
         && getter.size() <= GETTER
      {
         floats.extend(getter.steps().iter().flat_map(|inner| {
            accesses(ix, inner)
               .into_iter()
               .filter(|access| !access.write && access.base == first && access.size == 4)
               .filter_map(|access| usize::try_from(access.offset).ok())
         }));
      }
   }
   bounds.sort_unstable();
   bounds.dedup();
   let (&[hitbox_bounds], Some(&pressed_button)) = (bounds.as_slice(), bytes.first()) else {
      return None;
   };
   let position = floats.into_iter().filter(|&at| at < pressed_button).min()?;
   Some((hitbox_bounds, position, pressed_button))
}

fn pushed_wrappers(ix: &Index<'_>, push: usize, listeners: isize) -> Vec<usize> {
   const CALL_SLOT: usize = 5;
   const REACH: usize = 12;
   let (Some(vec), Some(vtable)) = (ix.isa.arg(0), ix.isa.arg(2)) else {
      return Vec::new();
   };
   let width = ix.image.pointer_width;
   let Ok(target) = ix.func(push) else {
      return Vec::new();
   };
   let mut found = Vec::new();
   for parent in target.callers().iter() {
      let steps = parent.steps();
      flow::walk(ix.isa, &steps, |at, step, regs| {
         if !matches!(step.op, Op::Call(callee) | Op::Jump(callee) if callee == push) {
            return;
         }
         let Val::Addr(table) = regs[usize::from(vtable)] else {
            return;
         };
         let mut held = vec;
         let field = steps[at.saturating_sub(REACH)..at]
            .iter()
            .rev()
            .find_map(|prev| {
               match prev.op {
                  Op::Offset { reg, offset, .. } if reg == held => Some(offset),
                  Op::Move { dst, src } if dst == held => {
                     held = src;
                     None
                  },
                  _ if prev.writes & 1 << held != 0 => Some(isize::MIN),
                  _ => None,
               }
            });
         if field == Some(listeners)
            && let Some(wrapper) = ix
               .image
               .read_usize(table + CALL_SLOT * width)
               .filter(|&wrapper| ix.image.is_code(wrapper))
         {
            found.push(wrapper);
         }
      });
   }
   found
}

fn push_copies(ix: &Index<'_>, push: usize) -> Vec<usize> {
   let Ok(func) = ix.func(push) else {
      return Vec::new();
   };
   let calls = func.calls();
   let Some(grow) = calls.first().and_then(|&grow| ix.func(grow).ok()) else {
      return Vec::new();
   };
   grow
      .callers()
      .iter()
      .filter(|copy| copy.size() == func.size() && copy.calls() == calls)
      .map(|copy| copy.start)
      .collect()
}

fn left_button(ix: &Index<'_>, wrappers: &[usize], pressed_button: usize) -> Found<Option<u8>> {
   let event = arg(ix, 1)?;
   let button = isize::try_from(pressed_button).map_err(|err| err.to_string())?;
   let mut counts = HashMap::<u64, usize>::new();
   for &wrapper in wrappers {
      let Ok(wrapper) = ix.func(wrapper) else {
         continue;
      };
      let steps = wrapper.steps();
      let events = holders(ix.isa, &steps, event);
      for (step, events) in steps.iter().zip(events) {
         if let Op::CmpMem {
            base,
            offset,
            size: 1,
            value,
         } = step.op
            && offset == button
            && value != 0xFF
            && events & 1 << base != 0
         {
            *counts.entry(value).or_default() += 1;
         }
      }
   }
   let mut ranked = counts
      .into_iter()
      .map(|(value, count)| (count, value))
      .collect::<Vec<(usize, u64)>>();
   ranked.sort_unstable_by(|a, b| b.cmp(a));
   let value = match ranked[..] {
      [] => return Ok(None),
      [(_, value)] => value,
      [(top, value), (next, _), ..] if top > next => value,
      _ => return Err(format!("pressed_button comparisons: {ranked:x?}")),
   };
   u8::try_from(value).map(Some).map_err(|err| err.to_string())
}
