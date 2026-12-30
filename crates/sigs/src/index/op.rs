use std::ops::Range;

use phoenix_hook::{
   arm64::Insn,
   image::Image,
};

mod aarch64;
mod x86;

pub type Reg = u8;

pub const PAIR_SPAN: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Isa {
   X86_64 { win64: bool },
   Aarch64,
}

impl Isa {
   #[cfg(target_arch = "aarch64")]
   pub const HOST: Self = Self::Aarch64;
   #[cfg(target_arch = "x86_64")]
   pub const HOST: Self = Self::X86_64 {
      win64: cfg!(windows),
   };

   const fn args(self) -> &'static [Reg] {
      match self {
         Self::X86_64 { win64: false } => &[7, 6, 2, 1, 8, 9],
         Self::X86_64 { win64: true } => &[1, 2, 8, 9],
         Self::Aarch64 => &[0, 1, 2, 3, 4, 5, 6, 7],
      }
   }

   #[must_use]
   pub const fn arg(self, index: usize) -> Option<Reg> {
      let args = self.args();
      if index < args.len() {
         Some(args[index])
      } else {
         None
      }
   }

   #[must_use]
   pub fn first_args<const N: usize>(self) -> [Reg; N] {
      const { assert!(N <= 4, "every platform passes four arguments in registers") };
      std::array::from_fn(|index| self.args()[index])
   }

   #[must_use]
   pub const fn sret(self) -> Reg {
      if matches!(self, Self::Aarch64) {
         8
      } else {
         self.args()[0]
      }
   }

   #[must_use]
   pub const fn slot(self) -> Option<Reg> {
      Some(self.sret())
   }

   #[must_use]
   pub const fn slot_arg(self, index: usize) -> Option<Reg> {
      let taken = if matches!(self, Self::Aarch64) { 0 } else { 1 };
      self.arg(index + taken)
   }

   #[must_use]
   pub const fn ret(self) -> Reg {
      0
   }

   #[must_use]
   pub const fn sp(self) -> Reg {
      match self {
         Self::X86_64 { .. } => 4,
         Self::Aarch64 => 31,
      }
   }

   #[must_use]
   pub const fn is_zero(self, value: Value) -> bool {
      match value {
         Value::Imm(number) => number == 0,
         Value::Reg(reg) => reg == 31 && matches!(self, Self::Aarch64),
      }
   }

   #[must_use]
   pub const fn caller_saved(self) -> u32 {
      const SYSTEM_V_ONLY: u32 = 0x00C0;
      match self {
         Self::Aarch64 => 0x4007_FFFF,
         Self::X86_64 { win64 } => 0x0F07 | if win64 { 0 } else { SYSTEM_V_ONLY },
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
   Reg(Reg),
   Imm(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
   Call(usize),
   Jump(usize),
   Fork(usize),
   Ret,
   Move {
      dst: Reg,
      src: Reg,
   },
   Imm {
      reg:   Reg,
      value: u64,
   },
   Addr {
      reg:    Reg,
      target: usize,
   },
   Offset {
      reg:  Reg,
      base: Reg,
      disp: isize,
   },
   Load {
      reg:  Reg,
      base: Reg,
      disp: isize,
      size: u8,
   },
   LoadPair {
      regs: [Reg; 2],
      base: Reg,
      disp: isize,
      size: u8,
   },
   LoadAt {
      reg:   Reg,
      base:  Reg,
      index: Reg,
      scale: u8,
      disp:  isize,
      size:  u8,
   },
   Store {
      value: Value,
      base:  Reg,
      disp:  isize,
      size:  u8,
   },
   StorePair {
      values: [Reg; 2],
      base:   Reg,
      disp:   isize,
      size:   u8,
   },
   Global {
      target: usize,
      store:  bool,
   },
   VecLoad {
      reg:  Reg,
      base: Reg,
      disp: isize,
      size: u8,
   },
   LoadWidePair {
      regs: [Reg; 2],
      base: Reg,
      disp: isize,
      size: u8,
   },
   VecStore {
      value: Reg,
      base:  Reg,
      disp:  isize,
      size:  u8,
   },
   StoreWidePair {
      values: [Reg; 2],
      base:   Reg,
      disp:   isize,
      size:   u8,
   },
   VecGlobal {
      reg:    Reg,
      target: usize,
      size:   u8,
   },
   Cmp {
      reg:   Reg,
      value: u64,
   },
   CmpMem {
      base:  Reg,
      disp:  isize,
      size:  u8,
      value: u64,
   },
   TestMem {
      base:  Reg,
      disp:  isize,
      size:  u8,
      value: u64,
   },
   Atomic {
      base: Reg,
      disp: isize,
   },
   Other,
}

impl Op {
   const fn place(&mut self) -> Option<(&mut Reg, &mut isize)> {
      match self {
         Self::Offset { base, disp, .. }
         | Self::Load { base, disp, .. }
         | Self::LoadPair { base, disp, .. }
         | Self::LoadAt { base, disp, .. }
         | Self::Store { base, disp, .. }
         | Self::StorePair { base, disp, .. }
         | Self::VecLoad { base, disp, .. }
         | Self::LoadWidePair { base, disp, .. }
         | Self::VecStore { base, disp, .. }
         | Self::StoreWidePair { base, disp, .. }
         | Self::CmpMem { base, disp, .. }
         | Self::TestMem { base, disp, .. }
         | Self::Atomic { base, disp } => Some((base, disp)),
         _ => None,
      }
   }

   const fn rebased(mut self, from: Reg, to: Reg, by: isize) -> Self {
      if let Some((base, disp)) = self.place()
         && *base == from
      {
         *base = to;
         *disp += by;
      }
      self
   }
}

#[derive(Clone, Copy, Debug)]
pub enum Native {
   X86(iced_x86::Mnemonic),
   Arm64(Insn),
}

#[derive(Clone, Copy, Debug)]
pub struct Step {
   pub at:         usize,
   pub len:        u8,
   pub op:         Op,
   pub moved_base: Option<(Reg, isize)>,
   pub writes:     u32,
   pub native:     Native,
}

#[derive(Clone, Copy)]
pub(crate) enum Detail {
   Everything,
   WithoutWrites,
}

#[must_use]
pub fn decode(image: &Image<'_>, isa: Isa, start: usize, end: usize) -> Vec<Step> {
   read_first_op(image, isa, start, end, usize::MAX)
}

#[must_use]
pub fn read_first_op(
   image: &Image<'_>,
   isa: Isa,
   start: usize,
   end: usize,
   limit: usize,
) -> Vec<Step> {
   let mut steps = Vec::new();
   decode_into(
      image,
      isa,
      start..end,
      limit,
      Detail::Everything,
      &mut steps,
   );
   steps
}

pub(crate) fn decode_into(
   image: &Image<'_>,
   isa: Isa,
   span: Range<usize>,
   limit: usize,
   detail: Detail,
   steps: &mut Vec<Step>,
) {
   steps.clear();
   let len = span.end.saturating_sub(span.start);
   let Some(code) = image.read(span.start, len) else {
      return;
   };
   match (isa, detail) {
      (Isa::X86_64 { .. }, _) => x86::decode(image, code, span.start, limit, detail, steps),
      (Isa::Aarch64, _) => aarch64::decode(image, code, span.start, limit, steps),
   }
   steps.truncate(limit);
}
