use std::ops::Range;

use phoenix_hook::{
   arm64::Insn,
   image::Image,
};

use crate::index::thumb;

mod aarch64;
#[cfg(desktop_locators)] mod x86;

pub type Reg = u8;

pub const PAIR_REACH: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Isa {
   #[cfg(desktop_locators)]
   X86_64 {
      win64: bool,
   },
   Aarch64,
   Thumb2,
}

impl Isa {
   #[cfg(target_arch = "aarch64")]
   pub const HOST: Self = Self::Aarch64;
   #[cfg(target_arch = "arm")]
   pub const HOST: Self = Self::Thumb2;
   #[cfg(target_arch = "x86_64")]
   pub const HOST: Self = Self::X86_64 {
      win64: cfg!(windows),
   };

   const fn args(self) -> &'static [Reg] {
      match self {
         #[cfg(desktop_locators)]
         Self::X86_64 { win64: false } => &[7, 6, 2, 1, 8, 9],
         #[cfg(desktop_locators)]
         Self::X86_64 { win64: true } => &[1, 2, 8, 9],
         Self::Aarch64 => &[0, 1, 2, 3, 4, 5, 6, 7],
         Self::Thumb2 => &[0, 1, 2, 3],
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
         #[cfg(desktop_locators)]
         Self::X86_64 { .. } => 4,
         Self::Aarch64 => 31,
         Self::Thumb2 => 13,
      }
   }

   #[must_use]
   pub const fn zero(self) -> Option<Reg> {
      if matches!(self, Self::Aarch64) {
         Some(31)
      } else {
         None
      }
   }

   #[must_use]
   pub fn is_zero(self, value: Value) -> bool {
      match value {
         Value::Imm(number) => number == 0,
         Value::Reg(reg) => self.zero() == Some(reg),
      }
   }

   #[must_use]
   pub const fn caller_saved(self) -> u32 {
      match self {
         #[cfg(desktop_locators)]
         Self::X86_64 { win64: true } => 0x0F07,
         #[cfg(desktop_locators)]
         Self::X86_64 { win64: false } => 0x0FC7,
         Self::Aarch64 => 0x4007_FFFF,
         Self::Thumb2 => 0x500F,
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
   Branch(usize),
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
      reg:    Reg,
      base:   Reg,
      offset: isize,
   },
   Load {
      reg:    Reg,
      base:   Reg,
      offset: isize,
      size:   u8,
   },
   LoadPair {
      regs:   [Reg; 2],
      base:   Reg,
      offset: isize,
      size:   u8,
   },
   LoadIndexed {
      reg:    Reg,
      base:   Reg,
      index:  Reg,
      scale:  u8,
      offset: isize,
      size:   u8,
   },
   Store {
      value:  Value,
      base:   Reg,
      offset: isize,
      size:   u8,
   },
   StorePair {
      values: [Reg; 2],
      base:   Reg,
      offset: isize,
      size:   u8,
   },
   Global {
      target: usize,
      store:  bool,
   },
   VecLoad {
      reg:    Reg,
      base:   Reg,
      offset: isize,
      size:   u8,
   },
   VecLoadPair {
      regs:   [Reg; 2],
      base:   Reg,
      offset: isize,
      size:   u8,
   },
   VecStore {
      value:  Reg,
      base:   Reg,
      offset: isize,
      size:   u8,
   },
   VecStorePair {
      values: [Reg; 2],
      base:   Reg,
      offset: isize,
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
      base:   Reg,
      offset: isize,
      size:   u8,
      value:  u64,
   },
   TestMem {
      base:   Reg,
      offset: isize,
      size:   u8,
      value:  u64,
   },
   Atomic {
      base:   Reg,
      offset: isize,
   },
   Other,
}

impl Op {
   #[cfg(desktop_locators)]
   const fn place(&mut self) -> Option<(&mut Reg, &mut isize)> {
      match self {
         Self::Offset { base, offset, .. }
         | Self::Load { base, offset, .. }
         | Self::LoadPair { base, offset, .. }
         | Self::LoadIndexed { base, offset, .. }
         | Self::Store { base, offset, .. }
         | Self::StorePair { base, offset, .. }
         | Self::VecLoad { base, offset, .. }
         | Self::VecLoadPair { base, offset, .. }
         | Self::VecStore { base, offset, .. }
         | Self::VecStorePair { base, offset, .. }
         | Self::CmpMem { base, offset, .. }
         | Self::TestMem { base, offset, .. }
         | Self::Atomic { base, offset } => Some((base, offset)),
         _ => None,
      }
   }

   #[cfg(desktop_locators)]
   const fn rebased(mut self, from: Reg, to: Reg, by: isize) -> Self {
      if let Some((base, offset)) = self.place()
         && *base == from
      {
         *base = to;
         *offset += by;
      }
      self
   }
}

#[derive(Clone, Copy, Debug)]
pub enum Native {
   #[cfg(desktop_locators)]
   X86(iced_x86::Mnemonic),
   Arm64(Insn),
   Thumb(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct Step {
   pub at:        usize,
   pub len:       u8,
   pub op:        Op,
   pub writeback: Option<(Reg, isize)>,
   pub writes:    u32,
   pub native:    Native,
}

#[derive(Clone, Copy)]
pub(crate) enum Detail {
   Everything,
   WithoutWrites,
}

#[must_use]
pub fn decode(image: &Image<'_>, isa: Isa, start: usize, end: usize) -> Vec<Step> {
   decode_head(image, isa, start, end, usize::MAX)
}

#[must_use]
pub fn decode_head(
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
      #[cfg(desktop_locators)]
      (Isa::X86_64 { .. }, _) => x86::decode(image, code, span.start, limit, detail, steps),
      (Isa::Aarch64, _) => aarch64::decode(image, code, span.start, limit, steps),
      (Isa::Thumb2, _) => thumb::decode(image, code, span.start, steps),
   }
   steps.truncate(limit);
}
