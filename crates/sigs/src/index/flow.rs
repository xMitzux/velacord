use std::collections::HashMap;

use crate::index::{
   Isa,
   Native,
   Op,
   Reg,
   Step,
   Value,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Val {
   #[default]
   Unknown,
   Stack(isize),
   Spilled {
      slot: isize,
      bias: isize,
   },
   Addr(usize),
   Imm(u64),
   Returned(isize),
}

impl Val {
   const fn offset(self, by: isize) -> Self {
      match self {
         Self::Stack(at) => Self::Stack(at + by),
         Self::Spilled { slot, bias } => {
            Self::Spilled {
               slot,
               bias: bias + by,
            }
         },
         Self::Addr(at) => Self::Addr(at.wrapping_add_signed(by)),
         Self::Returned(at) => {
            match at.checked_add(by) {
               Some(at) => Self::Returned(at),
               None => Self::Unknown,
            }
         },
         Self::Unknown | Self::Imm(_) => Self::Unknown,
      }
   }

   const fn loaded(self, offset: isize) -> Self {
      match self {
         Self::Stack(at) => {
            Self::Spilled {
               slot: at + offset,
               bias: 0,
            }
         },
         _ => Self::Unknown,
      }
   }
}

pub type Regs = [Val; 32];

#[cfg(desktop_locators)]
pub(crate) fn imm_of(value: Value, regs: &Regs) -> Option<u64> {
   match value {
      Value::Imm(imm) => Some(imm),
      Value::Reg(reg) => {
         match regs[usize::from(reg)] {
            Val::Imm(imm) => Some(imm),
            _ => None,
         }
      },
   }
}

#[must_use]
pub const fn calls(step: &Step) -> bool {
   match step.native {
      _ if matches!(step.op, Op::Call(_)) => true,
      #[cfg(desktop_locators)]
      Native::X86(iced_x86::Mnemonic::Call) => true,
      Native::Arm64(phoenix_hook::arm64::Insn::Blr { .. }) => true,
      Native::Thumb(word) => word >> 16 == 0 && word & 0xFF87 == 0x4780,
      _ => false,
   }
}

pub(crate) const fn jumps_away(step: &Step) -> bool {
   match step.native {
      #[cfg(desktop_locators)]
      Native::X86(iced_x86::Mnemonic::Jmp) => matches!(step.op, Op::Other),
      Native::Arm64(phoenix_hook::arm64::Insn::Br { .. }) => true,
      Native::Thumb(word) => word >> 16 == 0 && word & 0xFF87 == 0x4700,
      _ => false,
   }
}

fn meet(into: &mut Regs, other: &Regs) {
   for (mine, theirs) in into.iter_mut().zip(other) {
      if mine != theirs {
         *mine = Val::Unknown;
      }
   }
}

pub fn walk(isa: Isa, steps: &[Step], visit: impl FnMut(usize, &Step, &Regs)) {
   walk_from(isa, steps, false, visit);
}

pub fn walk_returned(isa: Isa, steps: &[Step], visit: impl FnMut(usize, &Step, &Regs)) {
   walk_from(isa, steps, true, visit);
}

fn walk_from(
   isa: Isa,
   steps: &[Step],
   mut returned: bool,
   mut visit: impl FnMut(usize, &Step, &Regs),
) {
   let sp = usize::from(isa.sp());
   let mut regs = [Val::Unknown; 32];
   regs[sp] = Val::Stack(0);
   let mut incoming = HashMap::<usize, Regs>::new();
   let mut ended = false;
   for (index, step) in steps.iter().enumerate() {
      if let Some(joined) = incoming.remove(&step.at) {
         if ended {
            regs = joined;
         } else {
            meet(&mut regs, &joined);
         }
      }
      ended = false;
      visit(index, step, &regs);

      let before = regs;
      for (reg, val) in regs.iter_mut().enumerate() {
         if step.writes & 1 << reg != 0 {
            *val = Val::Unknown;
         }
      }
      let mut set = |reg: Reg, val: Val| regs[usize::from(reg)] = val;
      let of = |reg: Reg| before[usize::from(reg)];
      match step.op {
         Op::Addr { reg, target } => set(reg, Val::Addr(target)),
         Op::Imm { reg, value } => set(reg, Val::Imm(value)),
         Op::Move { dst, src } => set(dst, of(src)),
         Op::Offset { reg, base, offset } => set(reg, of(base).offset(offset)),
         Op::Load {
            reg, base, offset, ..
         } => set(reg, of(base).loaded(offset)),
         Op::LoadIndexed { reg, .. } => set(reg, Val::Unknown),
         Op::LoadPair {
            regs: [first, second],
            base,
            offset,
            size,
         } => {
            set(first, of(base).loaded(offset));
            set(second, of(base).loaded(offset + isize::from(size)));
         },
         Op::Branch(target) => {
            incoming
               .entry(target)
               .and_modify(|joined| meet(joined, &regs))
               .or_insert(regs);
         },
         Op::Jump(target) => {
            incoming
               .entry(target)
               .and_modify(|joined| meet(joined, &regs))
               .or_insert(regs);
            ended = true;
         },
         Op::Ret => ended = true,
         _ => ended = jumps_away(step),
      }
      if calls(step) && !probes_stack(isa, steps, index) {
         for (reg, val) in regs.iter_mut().enumerate() {
            if isa.caller_saved() & 1 << reg != 0 {
               *val = Val::Unknown;
            }
         }
         if returned {
            returned = false;
            regs[usize::from(isa.ret())] = Val::Returned(0);
         }
      }
      if let Some((reg, by)) = step.writeback {
         regs[usize::from(reg)] = before[usize::from(reg)].offset(by);
      }
   }
}

pub fn follow(
   isa: Isa,
   steps: &[Step],
   entry: Reg,
   mut visit: impl FnMut(&Step, &dyn Fn(Reg) -> bool),
) {
   let mut copies = 1_u32 << entry;
   let mut spills = Vec::<(Reg, isize)>::new();
   for (index, step) in steps.iter().enumerate() {
      let holds = |reg: Reg| copies & 1 << reg != 0;
      visit(step, &holds);
      let (spill, alias) = match step.op {
         Op::Store {
            value: Value::Reg(value),
            base,
            offset,
            size: 8,
         } if holds(value) => (Some((base, offset)), None),
         Op::StorePair {
            values: [first, second],
            base,
            offset,
            size: 8,
         } if holds(first) || holds(second) => {
            (
               Some((base, if holds(first) { offset } else { offset + 8 })),
               None,
            )
         },
         Op::Move { dst, src } if holds(src) => (None, Some(dst)),
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } if spills.contains(&(base, offset)) => (None, Some(reg)),
         Op::LoadPair {
            regs: [first, second],
            base,
            offset,
            size: 8,
         } => {
            let slot = |at| spills.contains(&(base, at));
            let reg = if slot(offset) {
               Some(first)
            } else {
               slot(offset + 8).then_some(second)
            };
            (None, reg)
         },
         _ => (None, None),
      };
      copies &= !step.writes;
      if calls(step) && !probes_stack(isa, steps, index) {
         copies &= !isa.caller_saved();
      }
      spills.retain(|&(base, _)| step.writes & 1 << base == 0);
      spills.extend(spill);
      if let Some(dst) = alias {
         copies |= 1 << dst;
      }
   }
}

#[cfg(desktop_locators)]
pub(crate) fn probes_stack(isa: Isa, steps: &[Step], index: usize) -> bool {
   let size = match isa {
      Isa::X86_64 { win64: true } => isa.ret(),
      Isa::Aarch64 => 15,
      _ => return false,
   };
   index
      .checked_sub(1)
      .and_then(|at| steps.get(at))
      .is_some_and(|before| matches!(before.op, Op::Imm { reg, .. } if reg == size))
}

#[cfg(not(desktop_locators))]
pub(crate) const fn probes_stack(_isa: Isa, _steps: &[Step], _index: usize) -> bool {
   false
}
