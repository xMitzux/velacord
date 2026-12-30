use std::{
   iter,
   ops::Range,
};

pub use iced_x86::Register;
use iced_x86::{
   Decoder,
   DecoderOptions,
   FlowControl,
   Formatter,
   Instruction,
   IntelFormatter,
};

#[cfg(x86_desktop)]
pub use crate::patch::{
   Observer,
   HeldRegs,
   observe,
};
pub use crate::process::copy_from_process;
use crate::image::Image;

pub struct Line {
   pub target: Option<usize>,
   pub text:   String,
   pub addr:   usize,
   pub len:    usize,
}

pub struct ReferenceInCode {
   pub function: usize,
   pub line:     Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Abi {
   Win64,
   SysV,
}

impl Abi {
   #[must_use]
   pub const fn of(image: &Image<'_>) -> Self {
      if image.has_pdata() { Self::Win64 } else { Self::SysV }
   }

   #[must_use]
   pub const fn arg_regs(self) -> &'static [Register] {
      use Register::{
         R8,
         R9,
         RCX,
         RDI,
         RDX,
         RSI,
      };
      match self {
         Self::Win64 => &[RCX, RDX, R8, R9],
         Self::SysV => &[RDI, RSI, RDX, RCX, R8, R9],
      }
   }

   #[must_use]
   pub const fn arg(self, index: usize) -> Register {
      assert!(index < Self::Win64.arg_regs().len(), "Windows passes only four arguments in registers");
      self.arg_regs()[index]
   }
}

fn decoder(code: &[u8], at: usize) -> Decoder<'_> {
   Decoder::with_ip(64, code, at as u64, DecoderOptions::NONE)
}

pub(crate) fn instructions(code: &[u8], at: usize) -> impl Iterator<Item = Instruction> + '_ {
   let mut decoder = decoder(code, at);
   iter::from_fn(move || {
      let next = decoder.can_decode().then(|| decoder.decode());
      next.filter(|instruction| !instruction.is_invalid())
   })
}

const fn place(value: u64) -> usize {
   value as usize
}

fn target(instruction: &Instruction) -> Option<usize> {
   if instruction.is_ip_rel_memory_operand() {
      return Some(place(instruction.ip_rel_memory_address()));
   }
   match place(instruction.near_branch_target()) {
      0 => None,
      target => Some(target),
   }
}

fn line(instruction: &Instruction, formatter: &mut IntelFormatter) -> Line {
   let mut text = String::new();
   formatter.format(instruction, &mut text);
   Line { addr: place(instruction.ip()), len: instruction.len(), text, target: target(instruction) }
}

#[must_use]
pub fn disasm(code: &[u8], at: usize, count: usize) -> Vec<Line> {
   let mut formatter = IntelFormatter::new();
   instructions(code, at).take(count).map(|instruction| line(&instruction, &mut formatter)).collect()
}

pub(crate) fn leaves(instruction: &Instruction) -> bool {
   use FlowControl::{
      IndirectBranch,
      Return,
      UnconditionalBranch,
   };
   matches!(instruction.flow_control(), IndirectBranch | Return | UnconditionalBranch)
}

pub(crate) fn end_of_leaf(image: &Image<'_>, func: usize) -> Option<usize> {
   const LONGEST: usize = 0x1000;
   let mut furthest = func;
   for instruction in instructions(image.read(func, LONGEST)?, func) {
      let next = place(instruction.next_ip());
      let jump = place(instruction.near_branch_target());
      if (next..func + LONGEST).contains(&jump) {
         furthest = furthest.max(jump);
      }
      if leaves(&instruction) && furthest < next {
         return Some(next);
      }
   }
   None
}

pub(crate) fn distance(next: usize, to: usize) -> Option<[u8; 4]> {
   let distance = i32::try_from(to.wrapping_sub(next).cast_signed()).ok()?;
   Some(distance.to_le_bytes())
}

fn relative(code: &[u8], at: usize, len: usize) -> Option<usize> {
   let field = code.get(..len)?.last_chunk()?;
   (at + len).checked_add_signed(i32::from_le_bytes(*field) as isize)
}

#[must_use]
pub fn where_call_leads(image: &Image<'_>, code: &[u8], at: usize) -> Option<(usize, usize)> {
   match code {
      [0xE8, ..] => Some((5, relative(code, at, 5)?)),
      [0xFF, 0x15, ..] => {
         let callee = image.one_word_from(relative(code, at, 6)?)?;
         image.is_made_of_code(callee).then_some((6, callee))
      },
      _ => None,
   }
}

#[must_use]
pub fn jump_target(image: &Image<'_>, code: &[u8], at: usize) -> Option<usize> {
   match code {
      [0xE9, ..] => relative(code, at, 5),
      [0xFF, 0x25, ..] => image.one_word_from(relative(code, at, 6)?),
      _ => None,
   }
}

#[must_use]
pub fn references_in_code(image: &Image<'_>, targets: Range<usize>) -> Vec<ReferenceInCode> {
   let mut formatter = IntelFormatter::new();
   let refers = |(field, to): (usize, usize)| {
      let (function, end) = image.ends_of_function(field)?;
      let mut code = instructions(image.read(function, end - function)?, function);
      let instruction = code.find(|instruction| place(instruction.next_ip()) > field)?;
      let line = (target(&instruction) == Some(to)).then(|| line(&instruction, &mut formatter))?;
      Some(ReferenceInCode { function, line })
   };
   image.relative_references(targets).into_iter().filter_map(refers).collect()
}

#[must_use]
pub fn loads_of_literals(image: &Image<'_>, at: usize) -> Vec<ReferenceInCode> {
   const LONGEST_LITERAL: usize = 512;
   let mut loads = references_in_code(image, at.saturating_sub(LONGEST_LITERAL)..at + 1);
   let closest = loads.iter().map(|load| load.line.target).max().flatten();
   loads.retain(|load| load.line.target == closest);
   loads
}

#[cfg(test)]
mod tests {
   use std::borrow::Cow;

   use super::*;
   use crate::image::{
      Format,
      FunctionTable,
      Pdata,
      MappedPart,
   };

   const TEXT: usize = 0x2000;

   fn program(functions: &[&[u8]]) -> Image<'static> {
      let mut image = Image::new("", Format::Pe);
      let (mut code, mut rows) = (Vec::new(), Vec::new());
      for function in functions {
         let start = TEXT - 0x1000 + code.len();
         code.extend_from_slice(function);
         let end = TEXT - 0x1000 + code.len();
         rows.extend([start, end, 0].into_iter().flat_map(|field| (field as u32).to_le_bytes()));
         code.resize(code.len().next_multiple_of(16), 0xCC);
      }
      code.resize(0x1100, 0xCC);
      let table = Pdata::new(0x8664, 0x1000, 0x8000, rows.len()).unwrap();
      let segment = |addr: usize, bytes: Vec<u8>, holds_code: bool| {
         MappedPart { addr, bytes: Cow::Owned(bytes), holds_code, writable: false }
      };
      image.segments.extend([segment(TEXT, code, true), segment(0x8000, rows, false)]);
      image.table = FunctionTable::Pdata(table);
      image
   }

   #[test]
   fn a_leaf_without_a_table_entry_ends_at_its_last_return() {
      let mut image = program(&[&[0xC3]]);
      let leaf = [0x85, 0xC9, 0x74, 3, 0x31, 0xC0, 0xC3, 0xB8, 2, 0, 0, 0, 0x48, 0xFF, 0xC0, 0xC3];
      image.segments[0].bytes.to_mut()[64..80].copy_from_slice(&leaf);
      assert_eq!(end_of_leaf(&image, TEXT + 64), Some(TEXT + 80));
   }

   #[test]
   fn references_come_with_their_instruction() {
      let lea = [0x90, 0x48, 0x8D, 0x05, 0xF8, 0x5F, 0, 0, 0xC3];
      let near = [0x48, 0x8D, 0x05, 0xE5, 0x5F, 0, 0, 0xC3];
      let image = program(&[&lea, &near]);
      let refs = references_in_code(&image, 0x8000..0x8001);
      assert_eq!(refs.len(), 1);
      let line = &refs[0].line;
      assert_eq!((refs[0].function, line.addr, line.len, line.target), (TEXT, TEXT + 1, 7, Some(0x8000)));
      assert_eq!(line.text, "lea rax,[8000h]");
      let loads: Vec<usize> = loads_of_literals(&image, 0x8004).iter().map(|load| load.function).collect();
      assert_eq!(loads, [TEXT]);
      let loads: Vec<usize> = loads_of_literals(&image, 0x7FFE).iter().map(|load| load.function).collect();
      assert_eq!(loads, [TEXT + 16]);
   }

   #[test]
   fn calls_and_jumps_lead_somewhere() {
      let mut image = program(&[&[0xC3]]);
      image.segments[1].bytes.to_mut().extend((TEXT as u64).to_le_bytes());
      let slot = 0x8000 + 12;
      let through = |second: u8| [&[0xFF, second][..], &((slot - TEXT - 6) as u32).to_le_bytes()].concat();
      assert_eq!(where_call_leads(&image, &[0xE8, 0xFB, 0xFF, 0xFF, 0xFF], TEXT), Some((5, TEXT)));
      assert_eq!(where_call_leads(&image, &through(0x15), TEXT), Some((6, TEXT)));
      assert_eq!(jump_target(&image, &through(0x25), TEXT), Some(TEXT));
      assert_eq!(jump_target(&image, &[0xE9, 1, 0, 0, 0], TEXT), Some(TEXT + 6));
      assert_eq!((where_call_leads(&image, &[0xE8, 0], TEXT), jump_target(&image, &[0xC3], TEXT)), (None, None));
      assert_eq!((Abi::of(&image).arg(1), Abi::SysV.arg(1)), (Register::RDX, Register::RSI));
   }
}
