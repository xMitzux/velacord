use std::collections::HashSet;

use crate::index::{
   CodeMap,
   Func,
   Op,
   Place,
   Reg,
   RegSet,
   Step,
   Value,
};

#[derive(Clone, Copy)]
enum Known {
   Number(u64),
   Address(usize),
}

pub(super) struct Constant {
   pub at:    usize,
   pub place: Place,
   pub value: u64,
}

struct Tracked {
   regs:    [Option<Known>; 32],
   vectors: [Option<[u64; 2]>; 32],
}

impl Tracked {
   fn number(&self, value: Value) -> Option<u64> {
      match value {
         Value::Imm(number) => Some(number),
         Value::Reg(reg) => {
            match self.regs[usize::from(reg)] {
               Some(Known::Number(number)) => Some(number),
               _ => None,
            }
         },
      }
   }

   fn advance(&mut self, ix: &CodeMap<'_>, step: &Step) {
      const VECTOR: u8 = 16;
      let loaded = match step.op {
         Op::VecGlobal {
            reg,
            target,
            size: VECTOR,
         } => Some((reg, Some(target))),
         Op::VecLoad {
            reg,
            base,
            disp,
            size: VECTOR,
         } => {
            let from = match self.regs[usize::from(base)] {
               Some(Known::Address(at)) => at.checked_add_signed(disp),
               _ => None,
            };
            Some((reg, from))
         },
         _ => None,
      };
      if let Some((reg, from)) = loaded {
         let words = from.and_then(|at| Some([ix.bytes(at)?, ix.bytes(at + 8)?]));
         self.vectors[usize::from(reg)] = words.map(|words| words.map(u64::from_le_bytes));
      }
      for (reg, known) in self.regs.iter_mut().enumerate() {
         if step.writes & 1 << reg != 0 {
            *known = None;
         }
      }
      match step.op {
         Op::Imm { reg, value } => self.regs[usize::from(reg)] = Some(Known::Number(value)),
         Op::Addr { reg, target } => self.regs[usize::from(reg)] = Some(Known::Address(target)),
         _ => {},
      }
   }
}

pub(super) fn constants(ix: &CodeMap<'_>, steps: &[Step]) -> Vec<Constant> {
   let mut tracked = Tracked {
      regs:    [None; 32],
      vectors: [None; 32],
   };
   let mut found = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      for (value, place) in step.op.stores().filter(|(_, place)| place.size == 8) {
         let value = tracked.number(value);
         found.extend(value.map(|value| Constant { at, place, value }));
      }
      if let Op::VecStore {
         value,
         base,
         disp,
         size: 16,
      } = step.op
         && let Some([first, second]) = tracked.vectors[usize::from(value)]
      {
         let place = Place::word(base, disp);
         found.extend(
            [(place, first), (place.next(), second)]
               .map(|(place, value)| Constant { at, place, value }),
         );
      }
      tracked.advance(ix, step);
   }
   found
}

pub(super) fn ever_copies(steps: &[Step], entry: Reg) -> RegSet {
   let mut copies = RegSet::of(entry);
   for step in steps {
      if let Op::Move { dst, src } = step.op
         && copies.has(src)
      {
         copies.add(dst);
      }
   }
   copies
}

pub(super) fn factor(ix: &CodeMap<'_>, step: &Step) -> Option<u64> {
   use iced_x86::Mnemonic;

   use crate::index::Native;
   if matches!(step.native, Native::X86(Mnemonic::Imul)) {
      let insn = ix.x86(step).filter(|insn| insn.op_count() == 3)?;
      return insn.try_immediate(2).ok();
   }
   step.op.constant().map(|(_, value)| value)
}

pub(super) fn factors(ix: &CodeMap<'_>, func: &Func<'_>) -> HashSet<u64> {
   let steps = func.plain_steps();
   steps.iter().filter_map(|step| factor(ix, step)).collect()
}
