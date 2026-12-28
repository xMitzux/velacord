use std::collections::HashMap;

use phoenix_hook::arm64::Insn;

use crate::index::{
   Isa,
   Native,
   Op,
   Reg,
   RegSet,
   Step,
};

const GIVEN: isize = 1 << 40;
const FIRST_GIVEN: isize = GIVEN / 2;

pub type Regs = [Val; 32];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Val {
   #[default]
   Unknown,
   Imm(u64),
   Addr(usize),
   Stack(isize),
   Spilled {
      slot: isize,
      bias: isize,
   },
}

impl Val {
   #[must_use]
   pub const fn from_given(offset: isize) -> Self {
      Self::Stack(GIVEN + offset)
   }

   #[must_use]
   pub const fn given(self) -> Option<isize> {
      match self {
         Self::Stack(at @ FIRST_GIVEN..) => Some(at - GIVEN),
         _ => None,
      }
   }

   #[must_use]
   pub const fn stack(self) -> Option<isize> {
      match self {
         Self::Stack(FIRST_GIVEN..) => None,
         Self::Stack(at) => Some(at),
         _ => None,
      }
   }

   #[must_use]
   pub const fn read_from_given(self) -> Option<(isize, isize)> {
      match self {
         Self::Spilled {
            slot: slot @ FIRST_GIVEN..,
            bias,
         } => Some((slot - GIVEN, bias)),
         _ => None,
      }
   }

   pub(crate) const fn offset(self, by: isize) -> Self {
      match self {
         Self::Addr(at) => Self::Addr(at.wrapping_add_signed(by)),
         Self::Stack(at) => Self::Stack(at + by),
         Self::Spilled { slot, bias } => {
            Self::Spilled {
               slot,
               bias: bias + by,
            }
         },
         Self::Unknown | Self::Imm(_) => Self::Unknown,
      }
   }

   const fn read_at(self, offset: isize) -> Self {
      if let Self::Stack(at) = self {
         Self::Spilled {
            slot: at + offset,
            bias: 0,
         }
      } else {
         Self::Unknown
      }
   }
}

enum Unnamed {
   Call,
   Jump,
}

const fn unnamed(step: &Step) -> Option<Unnamed> {
   const RETURNS: u32 = 0x80;
   match step.native {
      #[cfg(desktop_locators)]
      Native::X86(iced_x86::Mnemonic::Call) => Some(Unnamed::Call),
      #[cfg(desktop_locators)]
      Native::X86(iced_x86::Mnemonic::Jmp) if matches!(step.op, Op::Other) => Some(Unnamed::Jump),
      Native::Arm64(Insn::Blr { .. }) => Some(Unnamed::Call),
      Native::Arm64(Insn::Br { .. }) => Some(Unnamed::Jump),
      Native::Thumb(insn @ 0x4700..0x4800) if insn.trailing_zeros() > 2 => {
         Some(if insn & RETURNS == 0 {
            Unnamed::Jump
         } else {
            Unnamed::Call
         })
      },
      _ => None,
   }
}

#[must_use]
pub const fn calls(step: &Step) -> bool {
   matches!(step.op, Op::Call(_)) || matches!(unnamed(step), Some(Unnamed::Call))
}

pub(crate) const fn jumps_away(step: &Step) -> bool {
   matches!(unnamed(step), Some(Unnamed::Jump))
}

#[cfg(desktop_locators)]
pub(crate) fn probes_stack(isa: Isa, steps: &[Step], index: usize) -> bool {
   let size = match isa {
      Isa::Aarch64 => 15,
      Isa::X86_64 { win64: true } => 0,
      _ => return false,
   };
   let before = index.checked_sub(1).and_then(|before| steps.get(before));
   let number = before.and_then(|before| before.op.constant());
   number.is_some_and(|(reg, _)| reg == size)
}

#[cfg(not(desktop_locators))]
pub(crate) const fn probes_stack(_: Isa, _: &[Step], _: usize) -> bool {
   false
}

fn clobbered(isa: Isa, steps: &[Step], index: usize) -> u32 {
   if calls(&steps[index]) && !probes_stack(isa, steps, index) {
      isa.caller_saved()
   } else {
      0
   }
}

pub fn walk(isa: Isa, steps: &[Step], visit: impl FnMut(usize, &Step, &Regs)) {
   walk_given(isa, steps, &[], visit);
}

pub fn walk_given(
   isa: Isa,
   steps: &[Step],
   given: &[(Reg, isize)],
   mut visit: impl FnMut(usize, &Step, &Regs),
) {
   let mut state = State::default();
   state.regs[usize::from(isa.sp())] = Val::Stack(0);
   for &(reg, offset) in given {
      state.regs[usize::from(reg)] = Val::from_given(offset);
   }
   for (index, step) in steps.iter().enumerate() {
      state.arrive(step.at);
      visit(index, step, &state.regs);
      state.pass(step, clobbered(isa, steps, index));
   }
}

#[derive(Default)]
struct State {
   regs:     Regs,
   ended:    bool,
   arriving: HashMap<usize, Regs>,
}

impl State {
   fn arrive(&mut self, at: usize) {
      let ended = std::mem::take(&mut self.ended);
      if let Some(joined) = self.arriving.remove(&at) {
         if ended {
            self.regs = joined;
         } else {
            meet(&mut self.regs, &joined);
         }
      }
   }

   fn leave(&mut self, target: usize) {
      let joined = self.arriving.entry(target).or_insert(self.regs);
      meet(joined, &self.regs);
   }

   fn pass(&mut self, step: &Step, clobbered: u32) {
      let before = self.regs;
      let of = |reg: Reg| before[usize::from(reg)];
      self.forget(step.writes);
      let regs = &mut self.regs;
      let mut set = |reg: Reg, val: Val| regs[usize::from(reg)] = val;
      match step.op {
         Op::Move { dst, src } => set(dst, of(src)),
         Op::Imm { reg, value } => set(reg, Val::Imm(value)),
         Op::Addr { reg, target } => set(reg, Val::Addr(target)),
         Op::Offset { reg, base, offset } => set(reg, of(base).offset(offset)),
         Op::LoadIndexed { reg, .. } => set(reg, Val::Unknown),
         _ => {
            for (reg, from) in step.op.loads() {
               set(reg, of(from.base).read_at(from.offset));
            }
         },
      }
      if let Op::Branch(target) | Op::Jump(target) = step.op {
         self.leave(target);
      }
      self.ended = matches!(step.op, Op::Jump(_) | Op::Ret) || jumps_away(step);
      self.forget(clobbered);
      if let Some((reg, by)) = step.writeback {
         self.regs[usize::from(reg)] = of(reg).offset(by);
      }
   }

   fn forget(&mut self, lost: u32) {
      for (reg, val) in self.regs.iter_mut().enumerate() {
         if lost >> reg & 1 == 1 {
            *val = Val::Unknown;
         }
      }
   }
}

fn meet(into: &mut Regs, other: &Regs) {
   for (val, other) in into.iter_mut().zip(other) {
      if val != other {
         *val = Val::Unknown;
      }
   }
}

pub fn follow(
   isa: Isa,
   steps: &[Step],
   entry: Reg,
   mut visit: impl FnMut(&Step, &dyn Fn(Reg) -> bool),
) {
   let mut copies = RegSet::of(entry);
   let mut spills = Vec::<(Reg, isize)>::new();
   for (index, step) in steps.iter().enumerate() {
      visit(step, &|reg| copies.has(reg));
      let spilled = step
         .op
         .stores()
         .find(|&(value, into)| into.size == 8 && copies.holds(value));
      let loaded = step
         .op
         .loads()
         .find(|(_, from)| from.size == 8 && spills.contains(&(from.base, from.offset)));
      let copy = match step.op {
         Op::Move { dst, src } if copies.has(src) => Some(dst),
         _ => loaded.map(|(reg, _)| reg),
      };
      copies.forget(step.writes | clobbered(isa, steps, index));
      spills.retain(|&(base, _)| !step.sets(base));
      spills.extend(spilled.map(|(_, into)| (into.base, into.offset)));
      if let Some(reg) = copy {
         copies.add(reg);
      }
   }
}
