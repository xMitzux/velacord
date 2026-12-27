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
   Regs,
   observe,
};
pub use crate::process::read_memory;
use crate::image::Image;

const ENTRY_JUMP: usize = 14;

pub struct Line {
   pub addr:   usize,
   pub len:    usize,
   pub text:   String,
   pub target: Option<usize>,
}

pub struct CodeRef {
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

fn instructions(code: &[u8], at: usize) -> impl Iterator<Item = Instruction> + '_ {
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

fn leaves(instruction: &Instruction) -> bool {
   use FlowControl::{
      IndirectBranch,
      Return,
      UnconditionalBranch,
   };
   matches!(instruction.flow_control(), IndirectBranch | Return | UnconditionalBranch)
}

fn end_of_leaf(image: &Image<'_>, func: usize) -> Option<usize> {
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

pub fn displaced(image: &Image<'_>, func: usize) -> Result<Vec<Instruction>, String> {
   let end = match image.function_bounds(func) {
      Some((start, end)) if start == func => end,
      Some((start, _)) => return Err(format!("{func:#x} belongs to the function at {start:#x}")),
      None => end_of_leaf(image, func).ok_or_else(|| format!("{func:#x} has no known end"))?,
   };
   let code = image.read(func, end - func).ok_or_else(|| format!("{func:#x} is not mapped"))?;
   let mut opening = Vec::new();
   let mut covered = 0;
   for instruction in instructions(code, func) {
      covered += instruction.len();
      opening.push(instruction);
      let stops = leaves(&instruction) || instruction.flow_control() == FlowControl::Interrupt;
      if covered >= ENTRY_JUMP || stops {
         break;
      }
   }
   if covered < ENTRY_JUMP {
      return Err(format!("{func:#x} has only {covered} usable bytes, a hook needs {ENTRY_JUMP}"));
   }

   let inside = func + 1..func + covered;
   for instruction in decoder(code, func) {
      if inside.contains(&place(instruction.near_branch_target())) {
         return Err(format!("{:#x} jumps into the opening of {func:#x}", instruction.ip()));
      }
   }
   Ok(opening)
}

fn relative(code: &[u8], at: usize, len: usize) -> Option<usize> {
   let field = code.get(..len)?.last_chunk()?;
   (at + len).checked_add_signed(i32::from_le_bytes(*field) as isize)
}

#[must_use]
pub fn call_target(image: &Image<'_>, code: &[u8], at: usize) -> Option<(usize, usize)> {
   match code {
      [0xE8, ..] => Some((5, relative(code, at, 5)?)),
      [0xFF, 0x15, ..] => {
         let callee = image.read_usize(relative(code, at, 6)?)?;
         image.is_code(callee).then_some((6, callee))
      },
      _ => None,
   }
}

#[must_use]
pub fn jump_target(image: &Image<'_>, code: &[u8], at: usize) -> Option<usize> {
   match code {
      [0xE9, ..] => relative(code, at, 5),
      [0xFF, 0x25, ..] => image.read_usize(relative(code, at, 6)?),
      _ => None,
   }
}

#[must_use]
pub fn code_refs(image: &Image<'_>, targets: Range<usize>) -> Vec<CodeRef> {
   let mut formatter = IntelFormatter::new();
   let refers = |(field, to): (usize, usize)| {
      let (function, end) = image.function_bounds(field)?;
      let mut code = instructions(image.read(function, end - function)?, function);
      let instruction = code.find(|instruction| place(instruction.next_ip()) > field)?;
      let line = (target(&instruction) == Some(to)).then(|| line(&instruction, &mut formatter))?;
      Some(CodeRef { function, line })
   };
   image.rip_refs(targets).into_iter().filter_map(refers).collect()
}

#[must_use]
pub fn literal_loads(image: &Image<'_>, at: usize) -> Vec<CodeRef> {
   const LONGEST_LITERAL: usize = 512;
   let mut loads = code_refs(image, at.saturating_sub(LONGEST_LITERAL)..at + 1);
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
      Segment,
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
      let segment = |addr: usize, bytes: Vec<u8>, executable: bool| {
         Segment { addr, bytes: Cow::Owned(bytes), executable, writable: false }
      };
      image.segments.extend([segment(TEXT, code, true), segment(0x8000, rows, false)]);
      image.table = FunctionTable::Pdata(table);
      image
   }

   #[test]
   fn the_opening_of_a_function_makes_room_for_a_hook() {
      let long = [0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0x4C, 0x24, 0x30, 0xB8, 1, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0xC3];
      let short = [0xB8, 1, 0, 0, 0, 0xC3];
      let mut back = long;
      back[14..16].copy_from_slice(&[0xEB, 0xF4]);
      let image = program(&[&long, &short, &back]);
      let opening = displaced(&image, TEXT).unwrap();
      assert_eq!((opening.len(), opening[2].next_ip()), (3, TEXT as u64 + 14));
      assert!(displaced(&image, TEXT + 4).unwrap_err().contains("belongs to the function at 0x2000"));
      assert!(displaced(&image, TEXT + 32).unwrap_err().contains("only 6 usable bytes"));
      assert!(displaced(&image, TEXT + 48).unwrap_err().contains("jumps into the opening"));
   }

   #[test]
   fn a_leaf_without_a_table_entry_ends_at_its_last_return() {
      let mut image = program(&[&[0xC3]]);
      let leaf = [0x85, 0xC9, 0x74, 3, 0x31, 0xC0, 0xC3, 0xB8, 2, 0, 0, 0, 0x48, 0xFF, 0xC0, 0xC3];
      image.segments[0].bytes.to_mut()[64..80].copy_from_slice(&leaf);
      assert_eq!(end_of_leaf(&image, TEXT + 64), Some(TEXT + 80));
      assert_eq!(displaced(&image, TEXT + 64).unwrap_err(), "0x2040 has only 7 usable bytes, a hook needs 14");
   }

   #[test]
   fn references_come_with_their_instruction() {
      let lea = [0x90, 0x48, 0x8D, 0x05, 0xF8, 0x5F, 0, 0, 0xC3];
      let near = [0x48, 0x8D, 0x05, 0xE5, 0x5F, 0, 0, 0xC3];
      let image = program(&[&lea, &near]);
      let refs = code_refs(&image, 0x8000..0x8001);
      assert_eq!(refs.len(), 1);
      let line = &refs[0].line;
      assert_eq!((refs[0].function, line.addr, line.len, line.target), (TEXT, TEXT + 1, 7, Some(0x8000)));
      assert_eq!(line.text, "lea rax,[8000h]");
      let loads: Vec<usize> = literal_loads(&image, 0x8004).iter().map(|load| load.function).collect();
      assert_eq!(loads, [TEXT]);
      let loads: Vec<usize> = literal_loads(&image, 0x7FFE).iter().map(|load| load.function).collect();
      assert_eq!(loads, [TEXT + 16]);
   }

   #[test]
   fn calls_and_jumps_lead_somewhere() {
      let mut image = program(&[&[0xC3]]);
      image.segments[1].bytes.to_mut().extend((TEXT as u64).to_le_bytes());
      let slot = 0x8000 + 12;
      let through = |second: u8| [&[0xFF, second][..], &((slot - TEXT - 6) as u32).to_le_bytes()].concat();
      assert_eq!(call_target(&image, &[0xE8, 0xFB, 0xFF, 0xFF, 0xFF], TEXT), Some((5, TEXT)));
      assert_eq!(call_target(&image, &through(0x15), TEXT), Some((6, TEXT)));
      assert_eq!(jump_target(&image, &through(0x25), TEXT), Some(TEXT));
      assert_eq!(jump_target(&image, &[0xE9, 1, 0, 0, 0], TEXT), Some(TEXT + 6));
      assert_eq!((call_target(&image, &[0xE8, 0], TEXT), jump_target(&image, &[0xC3], TEXT)), (None, None));
      assert_eq!((Abi::of(&image).arg(1), Abi::SysV.arg(1)), (Register::RDX, Register::RSI));
   }
}
