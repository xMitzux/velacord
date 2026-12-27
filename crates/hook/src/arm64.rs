use std::{
   fmt,
   ops::Range,
   sync::PoisonError,
};

#[cfg(arm64_desktop)]
pub use crate::patch::{
   Observer,
   Regs,
   observe,
};
use crate::{
   image::{
      Format,
      Image,
      Segment,
   },
   parallel,
   sorted,
};

pub type Reg = u8;

const WORD: usize = 4;
const ZERO: Reg = 31;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Insn {
   AddImm { rd: Reg, rn: Reg, imm: usize },
   Adr { rd: Reg, target: usize },
   Adrp { rd: Reg, page: usize },
   B { target: usize },
   BCond { cond: u8, target: usize },
   Bic { rd: Reg, rn: Reg, rm: Reg, wide: bool },
   Bl { target: usize },
   Blr { rn: Reg },
   Br { rn: Reg },
   Cbz { rt: Reg, nonzero: bool, target: usize },
   CmnImm { rn: Reg, imm: usize, wide: bool },
   CmpImm { rn: Reg, imm: usize, wide: bool },
   CmpReg { rn: Reg, rm: Reg, wide: bool },
   Cset { rd: Reg, cond: u8 },
   Csinc { rd: Reg, rn: Reg, rm: Reg, cond: u8, wide: bool },
   LdAdd { rs: Reg, rt: Reg, rn: Reg, size: usize },
   Load { rt: Reg, rn: Reg, offset: usize, size: usize },
   LoadReg { rt: Reg, rn: Reg, rm: Reg, size: usize },
   MovK { rd: Reg, imm: u16, shift: u8, wide: bool },
   MovN { rd: Reg, imm: u64, wide: bool },
   MovReg { rd: Reg, rm: Reg, wide: bool },
   MovZ { rd: Reg, imm: u64, wide: bool },
   Ret,
   Store { rt: Reg, rn: Reg, offset: usize, size: usize },
   Tbz { rt: Reg, bit: u8, nonzero: bool, target: usize },
   Writeback { rt: Reg, rn: Reg, imm: isize, load: bool },
   Other(u32),
}

#[derive(Clone, Copy)]
struct Word(u32);

impl Word {
   const fn bits(self, from: u32, count: u32) -> u32 {
      self.0 >> from & ((1 << count) - 1)
   }

   const fn bit(self, at: u32) -> bool {
      self.bits(at, 1) == 1
   }

   const fn signed(self, from: u32, count: u32) -> isize {
      let spare = 32 - count;
      (self.bits(from, count) << spare).cast_signed() as isize >> spare
   }

   const fn reg(self, from: u32) -> Reg {
      self.bits(from, 5) as Reg
   }

   const fn wide(self) -> bool {
      self.bit(31)
   }

   const fn size(self) -> usize {
      1 << self.bits(30, 2)
   }

   const fn cond(self) -> u8 {
      self.bits(12, 4) as u8
   }

   fn immediate(self, pc: usize) -> Option<Insn> {
      let (rd, rn, wide) = (self.reg(0), self.reg(5), self.wide());
      let kind = self.bits(29, 2);
      if self.bits(24, 5) == 0b10000 {
         let offset = self.signed(5, 19) << 2 | kind as isize;
         return Some(if wide {
            Insn::Adrp { rd, page: (pc >> 12 << 12).wrapping_add_signed(offset << 12) }
         } else {
            Insn::Adr { rd, target: pc.wrapping_add_signed(offset) }
         });
      }
      match (self.bits(23, 6), kind) {
         (0b10_0010, 0) => Some(Insn::AddImm { rd, rn, imm: self.shifted() }),
         (0b10_0010, 1) if rd == ZERO => Some(Insn::CmnImm { rn, imm: self.shifted(), wide }),
         (0b10_0010, 3) if rd == ZERO => Some(Insn::CmpImm { rn, imm: self.shifted(), wide }),
         (0b10_0101, 0) => Some(Insn::MovN { rd, imm: self.placed(), wide }),
         (0b10_0101, 2) => Some(Insn::MovZ { rd, imm: self.placed(), wide }),
         (0b10_0101, 3) => {
            let shift = self.bits(21, 2) as u8 * 16;
            Some(Insn::MovK { rd, imm: self.bits(5, 16) as u16, shift, wide })
         },
         _ => None,
      }
   }

   const fn shifted(self) -> usize {
      (self.bits(10, 12) as usize) << if self.bit(22) { 12 } else { 0 }
   }

   const fn placed(self) -> u64 {
      (self.bits(5, 16) as u64) << (self.bits(21, 2) * 16)
   }

   fn branch(self, pc: usize) -> Option<Insn> {
      const INDIRECT: u32 = 0xD61F_0000;
      const CALL: u32 = 0xD63F_0000;
      const RETURN: u32 = 0xD65F_03C0;

      let to = |from: u32, count: u32| pc.wrapping_add_signed(self.signed(from, count) << 2);
      let (rt, nonzero) = (self.reg(0), self.bit(24));
      let rn = self.reg(5);
      match self.bits(26, 5) {
         0b00101 if self.wide() => return Some(Insn::Bl { target: to(0, 26) }),
         0b00101 => return Some(Insn::B { target: to(0, 26) }),
         _ => {},
      }
      match self.bits(25, 6) {
         0b01_1010 => return Some(Insn::Cbz { rt, nonzero, target: to(5, 19) }),
         0b01_1011 => {
            let bit = (self.bits(31, 1) << 5 | self.bits(19, 5)) as u8;
            return Some(Insn::Tbz { rt, bit, nonzero, target: to(5, 14) });
         },
         _ => {},
      }
      if self.bits(24, 8) == 0x54 && !self.bit(4) {
         return Some(Insn::BCond { cond: self.bits(0, 4) as u8, target: to(5, 19) });
      }
      match self.0 ^ self.bits(5, 5) << 5 {
         INDIRECT => Some(Insn::Br { rn }),
         CALL => Some(Insn::Blr { rn }),
         _ if self.0 == RETURN => Some(Insn::Ret),
         _ => None,
      }
   }

   fn memory(self) -> Option<Insn> {
      let (rt, rn, rm, size) = (self.reg(0), self.reg(5), self.reg(16), self.size());
      let vector = self.bit(26);
      if self.bits(27, 3) != 0b111 || self.bit(25) {
         return None;
      }
      if self.bit(24) {
         let offset = self.bits(10, 12) as usize * size;
         return match self.bits(22, 2) {
            0 if !vector => Some(Insn::Store { rt, rn, offset, size }),
            1 if !vector => Some(Insn::Load { rt, rn, offset, size }),
            _ => None,
         };
      }
      if !self.bit(21) {
         let writes_back = self.bit(10);
         return writes_back.then(|| Insn::Writeback { rt, rn, imm: self.signed(12, 9), load: self.bit(22) });
      }
      match self.bits(10, 6) {
         0 if !vector => Some(Insn::LdAdd { rs: rm, rt, rn, size }),
         how if how & 3 == 2 && !vector && self.bits(22, 2) == 1 => Some(Insn::LoadReg { rt, rn, rm, size }),
         _ => None,
      }
   }

   fn registers(self) -> Option<Insn> {
      let (rd, rn, rm, wide) = (self.reg(0), self.reg(5), self.reg(16), self.wide());
      let plain = self.bits(10, 6) == 0;
      match self.bits(21, 10) {
         0b00_0101_0001 if plain => Some(Insn::Bic { rd, rn, rm, wide }),
         0b01_0101_0000 if plain && rn == ZERO => Some(Insn::MovReg { rd, rm, wide }),
         0b11_0101_1000 if plain && rd == ZERO => Some(Insn::CmpReg { rn, rm, wide }),
         0b00_1101_0100 if self.bits(10, 2) == 1 => Some(if rn == ZERO && rm == ZERO {
            Insn::Cset { rd, cond: self.cond() ^ 1 }
         } else {
            Insn::Csinc { rd, rn, rm, cond: self.cond(), wide }
         }),
         _ => None,
      }
   }
}

#[must_use]
pub fn decode(word: u32, pc: usize) -> Insn {
   let bits = Word(word);
   let known = match bits.bits(25, 4) {
      0b1000 | 0b1001 => bits.immediate(pc),
      0b1010 | 0b1011 => bits.branch(pc),
      0b0101 | 0b1101 => bits.registers(),
      0b0100 | 0b0110 | 0b1100 | 0b1110 => bits.memory(),
      _ => None,
   };
   known.unwrap_or(Insn::Other(word))
}

pub fn decode_all(code: &[u8], pc: usize) -> impl Iterator<Item = (usize, Insn)> + '_ {
   let places = (pc..).step_by(WORD);
   places.zip(code.as_chunks::<WORD>().0).map(|(at, word)| (at, decode(u32::from_le_bytes(*word), at)))
}

struct Name(Reg, bool, &'static str);

impl fmt::Display for Name {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      let Self(register, wide, last) = self;
      let letter = if *wide { "x" } else { "w" };
      match (*register, *last) {
         (ZERO, "sp") => out.write_str("sp"),
         (ZERO, last) => write!(out, "{letter}{last}"),
         _ => write!(out, "{letter}{register}"),
      }
   }
}

const fn number(register: Reg, wide: bool) -> Name {
   Name(register, wide, "zr")
}

const fn place(register: Reg) -> Name {
   Name(register, true, "sp")
}

const fn plain(register: Reg) -> Name {
   Name(register, true, "31")
}

const fn condition(cond: u8) -> &'static str {
   const NAMES: [&str; 16] =
      ["eq", "ne", "hs", "lo", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le", "al", "nv"];
   NAMES[cond as usize & 15]
}

const fn suffix(size: usize) -> &'static str {
   match size {
      1 => "b",
      2 => "h",
      _ => "",
   }
}

impl fmt::Display for Insn {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      let n = if let Self::Cbz { nonzero: true, .. } | Self::Tbz { nonzero: true, .. } = self { "n" } else { "" };
      match *self {
         Self::AddImm { rd, rn, imm } => write!(out, "add {}, {}, #{imm:#x}", place(rd), place(rn)),
         Self::Adr { rd, target } => write!(out, "adr {}, {target:#x}", number(rd, true)),
         Self::Adrp { rd, page } => write!(out, "adrp {}, {page:#x}", number(rd, true)),
         Self::B { target } => write!(out, "b {target:#x}"),
         Self::BCond { cond, target } => write!(out, "b.{} {target:#x}", condition(cond)),
         Self::Bic { rd, rn, rm, wide } => {
            write!(out, "bic {}, {}, {}", number(rd, wide), number(rn, wide), number(rm, wide))
         },
         Self::Bl { target } => write!(out, "bl {target:#x}"),
         Self::Blr { rn } => write!(out, "blr {}", number(rn, true)),
         Self::Br { rn } => write!(out, "br {}", number(rn, true)),
         Self::Cbz { rt, target, .. } => write!(out, "cb{n}z {}, {target:#x}", plain(rt)),
         Self::CmnImm { rn, imm, wide } => write!(out, "cmn {}, #{imm:#x}", number(rn, wide)),
         Self::CmpImm { rn, imm, wide } => write!(out, "cmp {}, #{imm:#x}", number(rn, wide)),
         Self::CmpReg { rn, rm, wide } => write!(out, "cmp {}, {}", number(rn, wide), number(rm, wide)),
         Self::Cset { rd, cond } => write!(out, "cset {}, {}", number(rd, false), condition(cond)),
         Self::Csinc { rd, rn, rm, cond, wide } => {
            let [rd, rn, rm] = [rd, rn, rm].map(|register| number(register, wide));
            write!(out, "csinc {rd}, {rn}, {rm}, {}", condition(cond))
         },
         Self::LdAdd { rs, rt, rn, size } => {
            let [rs, rt] = [rs, rt].map(|register| number(register, size == 8));
            write!(out, "ldadd{} {rs}, {rt}, [{}]", suffix(size), place(rn))
         },
         Self::Load { rt, rn, offset, size } => {
            write!(out, "ldr{} {}, [{}, #{offset:#x}]", suffix(size), number(rt, size == 8), place(rn))
         },
         Self::LoadReg { rt, rn, rm, size } => {
            let (rt, rm) = (number(rt, size == 8), number(rm, true));
            write!(out, "ldr{} {rt}, [{}, {rm}]", suffix(size), place(rn))
         },
         Self::MovK { rd, imm, shift, wide } => write!(out, "movk {}, #{imm:#x}, lsl #{shift}", number(rd, wide)),
         Self::MovN { rd, imm, wide } => write!(out, "movn {}, #{imm:#x}", number(rd, wide)),
         Self::MovReg { rd, rm, wide } => write!(out, "mov {}, {}", number(rd, wide), number(rm, wide)),
         Self::MovZ { rd, imm, wide } => write!(out, "mov {}, #{imm:#x}", number(rd, wide)),
         Self::Ret => out.write_str("ret"),
         Self::Store { rt, rn, offset, size } => {
            write!(out, "str{} {}, [{}, #{offset:#x}]", suffix(size), number(rt, size == 8), place(rn))
         },
         Self::Tbz { rt, bit, target, .. } => write!(out, "tb{n}z {}, #{bit}, {target:#x}", plain(rt)),
         Self::Writeback { rt, rn, imm, load } => {
            write!(out, "{} {}, [{}, #{imm:#x}]!", if load { "ldr" } else { "str" }, plain(rt), place(rn))
         },
         Self::Other(word) => write!(out, ".word {word:#010x}"),
      }
   }
}

#[must_use]
pub fn disasm(code: &[u8], pc: usize, count: usize) -> Vec<(usize, String)> {
   decode_all(code, pc).take(count).map(|(at, insn)| (at, insn.to_string())).collect()
}

#[must_use]
pub fn function(image: &Image<'_>, addr: usize) -> Option<(usize, Vec<(usize, Insn)>)> {
   let (start, end) = image.function_bounds(addr)?;
   let code = image.read(start, end - start)?;
   Some((start, decode_all(code, start).collect()))
}

#[must_use]
pub fn thunk_target(image: &Image<'_>, thunk: usize) -> Option<usize> {
   let mut insns = decode_all(image.read(thunk, 3 * WORD)?, thunk).map(|(_, insn)| insn);
   let (Insn::Adrp { rd: reg @ (16 | 17), page }, Insn::AddImm { rd, rn, imm }, Insn::Br { rn: to }) =
      (insns.next()?, insns.next()?, insns.next()?)
   else {
      return None;
   };
   ([rd, rn, to] == [reg; 3]).then(|| page + imm)
}

fn behind(image: &Image<'_>, callee: usize) -> Option<usize> {
   if image.format == Format::Pe {
      return thunk_target(image, callee);
   }
   if image.has_function_starts() {
      return None;
   }
   match decode(image.read_u32(callee)?, callee) {
      Insn::B { target } => Some(target).filter(|target| *target != callee),
      _ => None,
   }
}

struct Piece<'s> {
   segment: &'s Segment<'s>,
   bytes:   Range<usize>,
}

fn references(image: &Image<'_>, piece: &Piece<'_>, mut found: impl FnMut(usize, usize)) {
   const REACH: usize = 12 * WORD;

   let mut pages = [(0, 0); 32];
   let from = piece.bytes.start.saturating_sub(REACH);
   let first = piece.segment.addr + piece.bytes.start;
   for (at, insn) in decode_all(&piece.segment.bytes[from..piece.bytes.end], piece.segment.addr + from) {
      let on_page = |register: Reg, offset: usize| {
         let (until, page): (usize, usize) = pages[usize::from(register)];
         (at <= until).then(|| page.wrapping_add(offset))
      };
      let (target, goes_there) = match insn {
         Insn::Adrp { rd, page } => {
            pages[usize::from(rd)] = (at + REACH, page);
            continue;
         },
         Insn::AddImm { rn, imm, .. } => (on_page(rn, imm), false),
         Insn::Load { rn, offset, .. } | Insn::Store { rn, offset, .. } => (on_page(rn, offset), false),
         Insn::Adr { target, .. } => (Some(target), false),
         Insn::B { target } | Insn::Bl { target } => (Some(target), true),
         _ => continue,
      };
      let Some(target) = target.filter(|_| at >= first) else {
         continue;
      };
      found(at, target);
      if let Some(target) = goes_there.then(|| behind(image, target)).flatten() {
         found(at, target);
      }
   }
}

fn all_references(image: &Image<'_>, base: usize) -> Vec<u64> {
   const PIECE: usize = 8 << 20;

   let end = image.segments.iter().map(Segment::end).max().unwrap_or(base);
   let mut pieces = Vec::new();
   for segment in image.code() {
      let len = segment.bytes.len();
      let starts = (0..len).step_by(PIECE);
      pieces.extend(starts.map(|start| Piece { segment, bytes: start..len.min(start + PIECE) }));
   }
   sorted::join(parallel::each(&pieces, pieces.len(), |piece| {
      let mut keys = Vec::new();
      references(image, piece, |at, target| {
         if (base..end).contains(&target)
            && let (Ok(to), Ok(from)) = (u32::try_from(target - base), u32::try_from(at - base))
         {
            keys.push(u64::from(to) << 32 | u64::from(from));
         }
      });
      keys.sort_unstable();
      keys
   }))
}

#[must_use]
pub fn code_refs(image: &Image<'_>, targets: &[Range<usize>]) -> Vec<(usize, usize)> {
   let Some(base) = image.segments.iter().map(|segment| segment.addr).min() else {
      return Vec::new();
   };
   let mut references = image.references.lock().unwrap_or_else(PoisonError::into_inner);
   let keys = references.get_or_insert_with(|| all_references(image, base));
   let mut found = Vec::new();
   for wanted in targets {
      let target = |key: &u64| base + (key >> 32) as usize;
      let first = keys.partition_point(|key| target(key) < wanted.start);
      let known = keys[first..].iter().take_while(|key| target(key) < wanted.end);
      found.extend(known.map(|key| (base + *key as u32 as usize, target(key))));
   }
   found
}

#[cfg(test)]
mod tests {
   use std::borrow::Cow;

   use super::*;

   fn one(word: u32) -> String {
      decode(word, 0x10000).to_string()
   }

   #[test]
   fn instructions_read_as_in_the_manual() {
      for (word, text) in [
         (0xD65F_03C0, "ret"),
         (0x7100_081F, "cmp w0, #0x2"),
         (0xB100_041F, "cmn x0, #0x1"),
         (0x9140_07FF, "add sp, sp, #0x1000"),
         (0x1A9F_07E0, "cset w0, ne"),
         (0x9A81_0420, "csinc x0, x1, x1, eq"),
         (0x5280_0040, "mov w0, #0x2"),
         (0xF2A0_0023, "movk x3, #0x1, lsl #16"),
         (0x97FF_F3D6, "bl 0xcf58"),
         (0x5400_0041, "b.ne 0x10008"),
         (0xB500_0040, "cbnz x0, 0x10008"),
         (0xB7F8_005F, "tbnz x31, #63, 0x10008"),
         (0xB940_0BE1, "ldr w1, [sp, #0x8]"),
         (0x3900_1C41, "strb w1, [x2, #0x7]"),
         (0xF862_6820, "ldr x0, [x1, x2]"),
         (0xF8E0_0041, "ldadd x0, x1, [x2]"),
         (0x3CCB_8C60, "ldr x0, [x3, #0xb8]!"),
         (0xAA13_03E0, "mov x0, x19"),
         (0xEB01_001F, "cmp x0, x1"),
         (0x8A21_0000, "bic x0, x0, x1"),
         (0xD61F_0200, "br x16"),
         (0xD63F_0100, "blr x8"),
         (0xD503_201F, ".word 0xd503201f"),
      ] {
         assert_eq!(one(word), text);
      }
      assert_eq!(decode(0xF85F_8C20, 0), Insn::Writeback { rt: 0, rn: 1, imm: -8, load: true });
   }

   fn code(format: Format, words: &[u32]) -> Image<'static> {
      let mut image = Image::new("", format);
      let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
      let bytes = Cow::Owned(bytes);
      image.segments.push(Segment { addr: 0x1000, bytes, executable: true, writable: false });
      image
   }

   #[test]
   fn a_page_and_its_offset_make_a_reference() {
      let nop = 0xD503_201F;
      let mut words = vec![0x9000_0001, 0x9101_0020];
      words.extend([nop; 10]);
      words.extend([0xB940_2422, 0xB940_2822]);
      let image = code(Format::MachO, &words);
      assert_eq!(code_refs(&image, &[0x1000..0x2000]), [(0x1030, 0x1024)]);

      let mut words = vec![0x9000_0001, 0x9100_8020];
      words.resize(16, nop);
      let image = code(Format::MachO, &words);
      assert_eq!(code_refs(&image, &[0x1020..0x1021, 0x1021..0x1030]), [(0x1004, 0x1020)]);
      assert_eq!(code_refs(&Image::new("", Format::Elf), &[0..usize::MAX]), []);
   }

   #[test]
   fn a_call_also_refers_to_what_lies_behind_a_jump() {
      let words = [0x9400_0002, 0xD65F_03C0, 0x1400_0002, 0xD65F_03C0, 0xD65F_03C0];
      let every = 0x1000..0x1014;
      assert_eq!(code_refs(&code(Format::Elf, &words), &[every.clone()]), [
         (0x1000, 0x1008),
         (0x1000, 0x1010),
         (0x1008, 0x1010),
      ]);

      let words = [0x9400_0002, 0xD65F_03C0, 0x9000_0010, 0x9100_1210, 0xD61F_0200];
      let image = code(Format::Pe, &words);
      assert_eq!(thunk_target(&image, 0x1008), Some(0x1004));
      assert_eq!(code_refs(&image, &[0x1004..0x1005]), [(0x1000, 0x1004), (0x100C, 0x1004)]);
   }
}
