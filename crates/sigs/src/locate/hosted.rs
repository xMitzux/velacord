pub mod badge;
pub mod checkbox;
pub mod progress;
pub mod radio;
pub mod segmented;
pub mod slider;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Step,
      Value,
      flow::{
         self,
         Regs,
         Val,
      },
   },
   locate::{
      gpui::anchored,
      regs_of,
   },
};

#[must_use]
pub fn shown(found: Option<&impl std::fmt::Debug>) -> String {
   found.map_or_else(
      || "none on this build, which inlines its builders".to_owned(),
      |found| format!("{found:x?}"),
   )
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Call {
   pub callee: usize,
   pub args:   [Val; 4],
}

pub(crate) fn calls_from(ix: &Index<'_>, page: &Func<'_>, hit: usize) -> Found<Vec<Call>> {
   let steps = page.flat_steps();
   let regs = regs_of(ix, &steps);
   let from = steps
      .iter()
      .position(|step| matches!(step.op, Op::Addr { target, .. } if target == hit))
      .ok_or_else(|| format!("{page:?} doesn't load {hit:#x}"))?;
   Ok(steps
      .iter()
      .enumerate()
      .skip(from)
      .filter_map(|(at, step)| {
         let Op::Call(callee) = step.op else {
            return None;
         };
         Some(Call {
            callee,
            args: args(ix, &regs[at]),
         })
      })
      .collect())
}

fn args(ix: &Index<'_>, regs: &Regs) -> [Val; 4] {
   std::array::from_fn(|at| {
      ix.isa
         .slot_arg(at)
         .map_or(Val::Unknown, |reg| regs[usize::from(reg)])
   })
}

pub(crate) fn anchored_calls<'ix>(
   ix: &'ix Index<'ix>,
   anchor: &[u8],
) -> Found<(Func<'ix>, usize, Vec<Call>)> {
   let (page, _, hit) = anchored(ix, anchor)?;
   let calls = calls_from(ix, &page, hit)?;
   Ok((page, hit, calls))
}

pub(crate) fn into_any(ix: &Index<'_>, calls: &[Call]) -> Found<(usize, usize)> {
   calls
      .iter()
      .enumerate()
      .find(|(_, call)| {
         call
            .args
            .iter()
            .any(|arg| matches!(*arg, Val::Addr(at) if ix.location_at(at).is_some()))
      })
      .map(|(at, call)| (at, call.callee))
      .ok_or_else(|| "no into_any_element call".to_owned())
}

pub(crate) fn inlined(ix: &Index<'_>, page: &Func<'_>, hit: usize) -> bool {
   let steps = page.flat_steps();
   let regs = regs_of(ix, &steps);
   steps.iter().zip(&regs).any(|(step, regs)| {
      matches!(step.op, Op::Store { value: Value::Reg(reg), size: 8, .. }
         if regs[usize::from(reg)] == Val::Addr(hit))
   })
}

pub(crate) fn is_addr(arg: Val, at: usize) -> bool {
   arg == Val::Addr(at)
}

pub(crate) fn empty_vec(ix: &Index<'_>, builder: usize, align: u64) -> Found<usize> {
   let stored = slot_stores(ix, builder)?;
   let word = |offset: isize, value: u64| {
      stored
         .iter()
         .any(|store| store.offset == offset && store.size == 8 && store.value == Some(value))
   };
   let found = stored
      .iter()
      .filter(|store| store.size == 8 && store.value == Some(align))
      .filter(|store| word(store.offset - 8, 0) && word(store.offset + 8, 0))
      .map(|store| store.offset - 8)
      .collect::<Vec<isize>>();
   let [offset] = found[..] else {
      return Err(format!("{builder:#x} opens {} Vecs", found.len()));
   };
   usize::try_from(offset).map_err(|_| format!("{builder:#x} opens a Vec at {offset}"))
}

pub(crate) fn extent(ix: &Index<'_>, builder: usize, align: usize) -> Found<usize> {
   let end = slot_stores(ix, builder)?
      .iter()
      .filter_map(|store| usize::try_from(store.offset).ok().map(|at| at + store.size))
      .max()
      .ok_or_else(|| format!("{builder:#x} stores nothing into its return slot"))?;
   Ok(end.next_multiple_of(align))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Stored {
   pub offset: isize,
   pub size:   usize,
   pub value:  Option<u64>,
}

pub(crate) fn slot_stores(ix: &Index<'_>, builder: usize) -> Found<Vec<Stored>> {
   let steps = ix.func(builder)?.flat_steps();
   let regs = regs_of(ix, &steps);
   let slot = ix.isa.slot().ok_or("no return slot register")?;
   let mut bases = 1u32 << slot;
   let mut stored = Vec::new();
   for (step, regs) in steps.iter().zip(&regs) {
      let held = |reg: crate::index::Reg| bases & 1 << reg != 0;
      let value = |value: Value| {
         match value {
            Value::Imm(imm) => Some(imm),
            Value::Reg(reg) if ix.isa.zero() == Some(reg) => Some(0),
            Value::Reg(reg) => {
               match regs[usize::from(reg)] {
                  Val::Imm(imm) => Some(imm),
                  _ => None,
               }
            },
         }
      };
      if let Some((base, offset)) = zeroed(ix, step)
         && held(base)
      {
         stored.push(Stored {
            offset,
            size: 8,
            value: Some(0),
         });
      }
      match step.op {
         Op::Store {
            value: stored_value,
            base,
            offset,
            size,
         } if held(base) => {
            stored.push(Stored {
               offset,
               size: usize::from(size),
               value: value(stored_value),
            });
         },
         Op::StorePair {
            values,
            base,
            offset,
            size,
         } if held(base) => {
            let size = usize::from(size);
            for (at, reg) in values.into_iter().enumerate() {
               stored.push(Stored {
                  offset: offset + isize::try_from(at * size).unwrap_or(0),
                  size,
                  value: value(Value::Reg(reg)),
               });
            }
         },
         _ => {},
      }
      if let Op::Move { dst, src } = step.op {
         if held(src) {
            bases |= 1 << dst;
         } else {
            bases &= !(1 << dst);
         }
      } else if flow::calls(step) {
         bases &= !ix.isa.caller_saved();
      } else if step.writes & bases != 0 && !matches!(step.op, Op::Store { .. } | Op::StorePair { .. }) {
         bases &= !step.writes;
      }
   }
   Ok(stored)
}

fn zeroed(ix: &Index<'_>, step: &Step) -> Option<(crate::index::Reg, isize)> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
   };
   if !matches!(step.native, crate::index::Native::X86(Mnemonic::And)) {
      return None;
   }
   let code = ix.image.read(step.at, usize::from(step.len))?;
   let insn = Decoder::new(64, code, DecoderOptions::NONE).decode();
   let base = insn.memory_base();
   let zero = matches!(
      insn.op1_kind(),
      OpKind::Immediate8to64 | OpKind::Immediate32to64 | OpKind::Immediate8
   ) && insn.immediate(1) == 0;
   (insn.op0_kind() == OpKind::Memory
      && insn.memory_size().size() == 8
      && insn.memory_index() == iced_x86::Register::None
      && base.is_gpr64()
      && zero)
      .then(|| {
         let offset = isize::try_from(insn.memory_displacement64().cast_signed()).ok()?;
         Some((crate::index::Reg::try_from(base.number()).ok()?, offset))
      })?
}
