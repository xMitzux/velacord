use iced_x86::{
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};
use phoenix_hook::image::Format;

use crate::{
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      Step,
   },
   pick::Pick,
};

const QUAD: u32 = 160;

pub(super) fn strides(ix: &CodeMap<'_>, func: &Func<'_>, quads: usize) -> bool {
   if ix.isa != Isa::Aarch64 {
      return has_stride(&func.insns());
   }
   let steps = func.steps();
   uploads(ix, &steps, quads) || arm64_offset(ix, &steps) == Some(quads)
}

pub(super) fn offset(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<usize> {
   if ix.isa == Isa::Aarch64 {
      arm64_offset(ix, &func.steps())
   } else {
      x86_offset(&func.insns())
   }
}

#[derive(Clone, Copy)]
struct Product {
   reg: Register,
   by:  u32,
}

fn times(held: Option<Product>, insn: &Instruction) -> Option<Product> {
   let into = insn.op0_register().full_register();
   let (from, by) = match insn.mnemonic() {
      Mnemonic::Imul if insn.op_count() == 3 && insn.immediate(2) == u64::from(QUAD) => {
         (Register::None, QUAD)
      },
      Mnemonic::Lea
         if insn.memory_index_scale() == 4
            && insn.memory_base() != Register::None
            && insn.memory_base() == insn.memory_index()
            && insn.memory_displacement64() == 0 =>
      {
         (insn.memory_base().full_register(), 5)
      },
      Mnemonic::Shl if insn.op1_kind() == OpKind::Immediate8 && insn.immediate8() == 5 => {
         (into, 32)
      },
      _ => return held,
   };
   let before = held.filter(|held| held.reg == from);
   Some(Product {
      reg: into,
      by:  before.map_or(by, |before| before.by.saturating_mul(by)),
   })
}

fn has_stride(insns: &[Instruction]) -> bool {
   const NEAR: usize = 4;
   (0..insns.len()).any(|at| {
      let mut held = None;
      insns[at..].iter().take(NEAR).any(|insn| {
         held = times(held, insn);
         held.is_some_and(|held| held.by == QUAD)
      })
   })
}

fn word_from(insn: &Instruction) -> Option<(Register, u64)> {
   let base = insn.memory_base();
   let is_plain = insn.op_count() == 2
      && insn.op1_kind() == OpKind::Memory
      && insn.memory_index() == Register::None
      && base.is_gpr64()
      && !matches!(base, Register::RSP | Register::RBP);
   is_plain.then(|| (base, insn.memory_displacement64()))
}

fn summed(insn: &Instruction) -> Option<[Register; 2]> {
   let is_plain = insn.memory_index_scale() == 1 && insn.memory_displacement64() == 0;
   let terms = match (insn.mnemonic(), insn.op1_kind()) {
      (Mnemonic::Lea, _) if is_plain => [insn.memory_base(), insn.memory_index()],
      (Mnemonic::Add, OpKind::Register) => [insn.op0_register(), insn.op1_register()],
      _ => return None,
   };
   Some(terms.map(Register::full_register))
}

fn x86_offset(insns: &[Instruction]) -> Option<usize> {
   const WORD: u64 = 8;
   const NEAR: usize = 24;
   const AFTER: usize = 8;
   let lists = insns.iter().enumerate().filter_map(|(at, load)| {
      let (base, items_at) = word_from(load)?;
      if load.mnemonic() != Mnemonic::Mov || load.op0_kind() != OpKind::Register {
         return None;
      }
      let list = usize::try_from(items_at.checked_sub(WORD)?).ok()?;
      let len = (base, items_at.checked_add(WORD)?);
      let near = &insns[at.saturating_sub(NEAR)..(at + NEAR).min(insns.len())];
      if !near.iter().any(|insn| word_from(insn) == Some(len)) {
         return None;
      }
      let items = load.op0_register().full_register();
      let (mut held, mut bytes) = (None, None);
      let ends = insns[at + 1..].iter().take(AFTER).any(|insn| {
         let ends = bytes.is_some_and(|bytes| {
            let sum = summed(insn);
            sum == Some([items, bytes]) || sum == Some([bytes, items])
         });
         held = times(held, insn);
         bytes = held
            .filter(|held| held.by == QUAD)
            .map(|held| held.reg)
            .or(bytes);
         ends
      });
      ends.then_some(list)
   });
   lists.settled().into_iter().lone()
}

fn uploads(ix: &CodeMap<'_>, steps: &[Step], quads: usize) -> bool {
   const NEAR: usize = 8;
   const LEN: usize = 0x10;
   let quad = u64::from(QUAD);
   let sized = steps
      .iter()
      .any(|step| matches!(step.op, Op::Imm { value, .. } if value == quad));
   if ix.image.format != Format::Pe || !sized {
      return false;
   }
   steps.iter().enumerate().any(|(at, step)| {
      let near = &steps[at.saturating_sub(NEAR)..(at + NEAR).min(steps.len())];
      let len = step.op.loads_word().map(|(_, from)| from);
      let len = len.filter(|len| len.field() == Some(quads + LEN));
      len.is_some_and(|len| {
         near.iter().any(|step| {
            matches!(step.op, Op::Offset { base, disp, .. }
               if base == len.base && usize::try_from(disp) == Ok(quads))
         })
      })
   })
}

fn arm64_offset(ix: &CodeMap<'_>, steps: &[Step]) -> Option<usize> {
   const NEAR: usize = 8;
   const RESULT: u32 = 0x1F;
   steps.iter().enumerate().find_map(|(at, step)| {
      let (items, items_at) = step.op.loads_word()?;
      let list = items_at.field()?.checked_sub(8)?;
      let near = &steps[at + 1..steps.len().min(at + 1 + NEAR)];
      let (len_at, len) = near.iter().enumerate().find_map(|(at, step)| {
         let (len, _) = step
            .op
            .loads_word()
            .filter(|&(_, from)| from == items_at.next())?;
         Some((at, u32::from(len)))
      })?;
      let words = near[len_at + 1..]
         .iter()
         .filter_map(|step| ix.bytes(step.at).map(u32::from_le_bytes))
         .collect::<Vec<_>>();
      let times_5 = 0x8B00_0800 | len << 16 | len << 5 | len;
      let times_32 = 0xD37B_E800 | len << 5;
      let mut from_5 = words.iter().skip_while(|word| **word != times_5);
      let shifted = from_5.any(|word| word & !RESULT == times_32);
      let mut sizes = near.iter().filter_map(|step| step.op.constant());
      let multiplied = sizes.any(|(reg, size)| {
         let end = 0x9B00_0000 | u32::from(reg) << 16 | u32::from(items) << 10 | len << 5;
         size == u64::from(QUAD) && words.iter().any(|word| word & !RESULT == end)
      });
      (shifted || multiplied).then_some(list)
   })
}
