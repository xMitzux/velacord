use phoenix_hook::{
   arm64::{
      self,
      Insn,
   },
   image::{
      Format,
      Image,
   },
};

use super::{
   Native,
   Op,
   PAIR_SPAN,
   Reg,
   Step,
   Value,
};
use crate::index::RegSet;

const LEN: usize = 4;
const SP: Reg = 31;
const ZERO: u32 = 31;
const PROBE: Reg = 15;
const SUB_SP_BY_PROBE: u32 = 0xCB2F_73FF;

type Moved = Option<(Reg, isize)>;

pub(super) fn decode(
   image: &Image<'_>,
   code: &[u8],
   start: usize,
   limit: usize,
   steps: &mut Vec<Step>,
) {
   let code = &code[..code.len().min(limit.saturating_mul(LEN))];
   let words = code.as_chunks::<LEN>().0;
   let mut known = Known::default();
   steps.reserve(words.len());
   for ((at, insn), word) in arm64::decode_each(code, start).zip(words) {
      let word = Word(u32::from_le_bytes(*word));
      let (op, moved_base) = known.lower(at, insn, word);
      let writes = word.writes();
      known.pass(insn, op, writes);
      steps.push(Step {
         at,
         len: 4,
         op: if image.format == Format::Pe {
            past_thunk(image, op)
         } else {
            op
         },
         moved_base,
         writes,
         native: Native::Arm64(insn),
      });
   }
}

fn leads_to(insn: Insn) -> Option<Op> {
   let (way, target): (fn(usize) -> Op, _) = match insn {
      Insn::Bl { target } => (Op::Call, target),
      Insn::B { target } => (Op::Jump, target),
      Insn::BCond { target, .. } | Insn::Cbz { target, .. } | Insn::Tbz { target, .. } => {
         (Op::Fork, target)
      },
      _ => return None,
   };
   Some(way(target))
}

fn past_thunk(image: &Image<'_>, op: Op) -> Op {
   let behind = |target: usize| arm64::where_thunk_leads(image, target).unwrap_or(target);
   match op {
      Op::Call(target) => Op::Call(behind(target)),
      Op::Jump(target) => Op::Jump(behind(target)),
      _ => op,
   }
}

#[derive(Default)]
struct Known {
   passed:   usize,
   paged:    RegSet,
   pages:    [(usize, usize); 32],
   numbered: RegSet,
   numbers:  [u64; 32],
}

impl Known {
   fn page(&self, base: Reg) -> Option<usize> {
      let (set, page) = self.pages[usize::from(base)];
      let is_near = || self.passed - set <= PAIR_SPAN;
      (self.paged.has(base) && is_near()).then_some(page)
   }

   fn number(&self, reg: Reg) -> Option<u64> {
      let number = self.numbers[usize::from(reg)];
      self.numbered.has(reg).then_some(number)
   }

   fn lower(&self, at: usize, insn: Insn, word: Word) -> (Op, Moved) {
      match insn {
         Insn::Writeback { .. } => return word.access(),
         Insn::LoadReg { .. } => return (word.access().0, None),
         Insn::Other(SUB_SP_BY_PROBE) if let Some(units) = self.number(PROBE) => {
            let by = isize::try_from(units).ok();
            let by = by.and_then(|units| units.checked_mul(-16));
            return (Op::Other, by.map(|by| (SP, by)));
         },
         Insn::Other(_) if word.is_atomic() => {},
         Insn::Other(_) => {
            let (op, moved) = word.access();
            let op = match op {
               Op::VecLoad {
                  reg,
                  base,
                  disp,
                  size,
               } if let Some(page) = self.page(base) => {
                  Op::VecGlobal {
                     reg,
                     target: page.wrapping_add_signed(disp),
                     size,
                  }
               },
               Op::Other => word.literal(at).unwrap_or(op),
               _ => op,
            };
            return (op, moved);
         },
         _ => {},
      }
      (self.lower_plain(insn, word), None)
   }

   fn lower_paged(&self, insn: Insn) -> Option<Op> {
      let (base, disp) = match insn {
         Insn::AddImm { rn, imm, .. } => (rn, imm),
         Insn::Load { rt, rn, disp, .. } if u32::from(rt) != ZERO => (rn, disp),
         Insn::Store { rn, disp, .. } => (rn, disp),
         Insn::Adr { rd: reg, target }
         | Insn::Adrp {
            rd: reg,
            page: target,
         } => {
            return Some(Op::Addr { reg, target });
         },
         _ => return None,
      };
      let target = self.page(base)?.wrapping_add(disp);
      Some(match insn {
         Insn::AddImm { rd: reg, .. } => Op::Addr { reg, target },
         _ => {
            Op::Global {
               target,
               store: matches!(insn, Insn::Store { .. }),
            }
         },
      })
   }

   fn lower_plain(&self, insn: Insn, word: Word) -> Op {
      if let Some(op) = self.lower_paged(insn) {
         return op;
      }
      match insn {
         Insn::AddImm {
            rd: dst,
            rn: src,
            imm: 0,
         } => Op::Move { dst, src },
         Insn::AddImm {
            rd: reg,
            rn: base,
            imm,
         } => {
            Op::Offset {
               reg,
               base,
               disp: imm.cast_signed(),
            }
         },
         Insn::Load {
            rt: reg,
            rn: base,
            disp,
            size,
         } if u32::from(reg) != ZERO => {
            Op::Load {
               reg,
               base,
               disp: disp.cast_signed(),
               size: size.to_le_bytes()[0],
            }
         },
         Insn::Store {
            rt,
            rn: base,
            disp,
            size,
         } => {
            Op::Store {
               value: Value::Reg(rt),
               base,
               disp: disp.cast_signed(),
               size: size.to_le_bytes()[0],
            }
         },
         Insn::LdAdd { .. } | Insn::Other(_) => {
            Op::Atomic {
               base: word.reg(5),
               disp: 0,
            }
         },
         Insn::Ret => Op::Ret,
         _ => leads_to(insn).unwrap_or_else(|| self.lower_number(insn)),
      }
   }

   fn lower_number(&self, insn: Insn) -> Op {
      match insn {
         Insn::MovReg { rd, rm, .. } if u32::from(rm) == ZERO => {
            Op::Imm {
               reg:   rd,
               value: 0,
            }
         },
         Insn::MovReg { rd, rm, .. } => Op::Move { dst: rd, src: rm },
         Insn::MovZ {
            rd: reg,
            imm: value,
            ..
         } => Op::Imm { reg, value },
         Insn::MovN { rd: reg, imm, wide } => {
            Op::Imm {
               reg,
               value: sized(!imm, wide),
            }
         },
         Insn::MovK {
            rd: reg,
            imm,
            shift,
            ..
         } => {
            self.number(reg).map_or(Op::Other, |number| {
               let kept = number & !(0xFFFF << shift);
               Op::Imm {
                  reg,
                  value: kept | u64::from(imm) << shift,
               }
            })
         },
         Insn::CmpImm { rn: reg, imm, .. } => {
            Op::Cmp {
               reg,
               value: imm as u64,
            }
         },
         Insn::CmnImm { rn: reg, imm, wide } => {
            Op::Cmp {
               reg,
               value: sized((imm as u64).wrapping_neg(), wide),
            }
         },
         _ => Op::Other,
      }
   }

   fn pass(&mut self, insn: Insn, op: Op, writes: u32) {
      self.paged.forget(writes);
      self.numbered.forget(writes);
      if let Insn::Adrp { rd, page } = insn {
         self.paged.add(rd);
         self.pages[usize::from(rd)] = (self.passed, page);
      }
      if let Op::Imm { reg, value } = op {
         self.numbered.add(reg);
         self.numbers[usize::from(reg)] = value;
      }
      self.passed += 1;
   }
}

const fn sized(number: u64, wide: bool) -> u64 {
   if wide { number } else { number & 0xFFFF_FFFF }
}

#[derive(Clone, Copy)]
struct Word(u32);

impl Word {
   const fn bits(self, from: u32, count: u32) -> u32 {
      self.0 >> from & ((1 << count) - 1)
   }

   const fn bit(self, at: u32) -> bool {
      self.0 >> at & 1 == 1
   }

   const fn is(self, mask: u32, bits: u32) -> bool {
      self.0 & mask == bits
   }

   const fn signed(self, from: u32, count: u32) -> isize {
      let spare = 32 - count;
      ((self.bits(from, count) << spare).cast_signed() >> spare) as isize
   }

   const fn reg(self, from: u32) -> Reg {
      self.bits(from, 5).to_le_bytes()[0]
   }

   const fn mask(self, from: u32) -> u32 {
      match self.bits(from, 5) {
         ZERO => 0,
         reg => 1 << reg,
      }
   }

   const fn is_atomic(self) -> bool {
      self.is(0x3F00_0000, 0x0800_0000) || self.is(0x3F20_0C00, 0x3820_0000)
   }

   fn literal(self, at: usize) -> Option<Op> {
      let kind = self.bits(30, 2);
      let loads = self.is(0x3F00_0000, 0x1C00_0000) && kind != 3;
      loads.then(|| {
         Op::VecGlobal {
            reg:    self.reg(0),
            target: at.wrapping_add_signed(self.signed(5, 19) * 4),
            size:   4 << kind,
         }
      })
   }

   fn access(self) -> (Op, Moved) {
      const SUB: u32 = 0x5100_0000;
      if self.is(0x7F80_0000, SUB) {
         let by = self.bits(10, 12) << if self.bit(22) { 12 } else { 0 };
         let disp = -(by.cast_signed() as isize);
         return (
            Op::Offset {
               reg: self.reg(0),
               base: self.reg(5),
               disp,
            },
            None,
         );
      }
      match (self.bits(27, 3), self.bit(25)) {
         (0b101, false) => self.pair(),
         (0b111, false) => self.single(),
         _ => (Op::Other, None),
      }
   }

   fn pair(self) -> (Op, Moved) {
      const BEHIND: u32 = 1;
      const PLAIN: u32 = 2;
      let (how, kind) = (self.bits(23, 2), self.bits(30, 2));
      let (is_vector, loads) = (self.bit(26), self.bit(22));
      let size = match (is_vector, kind) {
         (true, _) => 4 << kind,
         (false, 2) => 8,
         (false, _) => 4,
      };
      let base = self.reg(5);
      let by = self.signed(15, 7) * isize::from(size);
      let moved = (how & BEHIND != 0).then_some((base, by));
      let disp = if how == BEHIND { 0 } else { by };
      let regs = [self.reg(0), self.reg(10)];
      let op = match (is_vector, loads) {
         (true, _) if how != PLAIN || kind == 3 => Op::Other,
         (true, true) => {
            Op::LoadWidePair {
               regs,
               base,
               disp,
               size,
            }
         },
         (true, false) => {
            Op::StoreWidePair {
               values: regs,
               base,
               disp,
               size,
            }
         },
         _ if how == 0 || kind == 3 || kind == 1 && !loads => return (Op::Other, None),
         (false, true) => {
            Op::LoadPair {
               regs,
               base,
               disp,
               size,
            }
         },
         (false, false) => {
            Op::StorePair {
               values: regs,
               base,
               disp,
               size,
            }
         },
      };
      (op, moved)
   }

   fn single(self) -> (Op, Moved) {
      const PLAIN: u32 = 0;
      const BEHIND: u32 = 1;
      const REGISTER: u32 = 2;
      const BEFORE: u32 = 3;
      let (kind, scale, how) = (self.bits(22, 2), self.bits(30, 2), self.bits(10, 2));
      let (reg, base) = (self.reg(0), self.reg(5));
      let by = self.signed(12, 9);
      if self.bit(26) {
         return if self.bit(24) {
            let steps = self.bits(10, 12).cast_signed() as isize;
            (self.vector(|size| steps * isize::from(size)), None)
         } else {
            match how {
               PLAIN if !self.bit(21) => (self.vector(|_| by), None),
               BEHIND | BEFORE if !self.bit(21) => (Op::Other, Some((base, by))),
               _ => (Op::Other, None),
            }
         };
      }
      let prefetches = scale == 3 && kind >= 2 || scale == 2 && kind == 3;
      if self.bit(24) || prefetches {
         return (Op::Other, None);
      }
      let size = 1 << scale;
      if self.bit(21) {
         let index = self.reg(16);
         let scale = if self.bit(12) { size } else { 1 };
         let load = Op::LoadAt {
            reg,
            base,
            index,
            scale,
            disp: 0,
            size,
         };
         return (
            if how == REGISTER && kind != 0 {
               load
            } else {
               Op::Other
            },
            None,
         );
      }
      let disp = if how == BEHIND { 0 } else { by };
      let op = match (how, kind) {
         (REGISTER, _) => return (Op::Other, None),
         (_, 0) => {
            Op::Store {
               value: Value::Reg(reg),
               base,
               disp,
               size,
            }
         },
         _ => {
            Op::Load {
               reg,
               base,
               disp,
               size,
            }
         },
      };
      (op, (how != PLAIN).then_some((base, by)))
   }

   fn vector(self, disp: impl Fn(u8) -> isize) -> Op {
      let (kind, scale) = (self.bits(22, 2), self.bits(30, 2));
      let size = match (scale, kind) {
         (0, 2 | 3) => 16,
         (_, 0 | 1) => 1 << scale,
         _ => return Op::Other,
      };
      let (reg, base, disp) = (self.reg(0), self.reg(5), disp(size));
      if kind & 1 == 1 {
         Op::VecLoad {
            reg,
            base,
            disp,
            size,
         }
      } else {
         Op::VecStore {
            value: reg,
            base,
            disp,
            size,
         }
      }
   }

   const fn writes(self) -> u32 {
      const RD: u32 = 0;
      const SECOND: u32 = 10;
      const STATUS: u32 = 16;
      const LINK: u32 = 1 << 30;
      let loads = self.bit(22);
      match self.bits(25, 4) {
         0b1000 | 0b1001 | 0b0101 | 0b1101 => self.mask(RD),
         0b1010 | 0b1011 if self.bits(26, 6) == 0b10_0101 => LINK,
         0b1010 | 0b1011 if self.is(0xFFFF_FC1F, 0xD63F_0000) => LINK,
         0b1010 | 0b1011 if self.bits(20, 12) == 0xD53 => self.mask(RD),
         0b0100 | 0b1100 => {
            match (self.bits(28, 2), self.bit(24)) {
               (0b10, _) if loads => self.mask(RD) | self.mask(SECOND),
               (0b10, _) => 0,
               (0b00, false) if loads => self.mask(RD) | self.mask(STATUS) | self.mask(SECOND),
               (0b00, false) => self.mask(RD) | self.mask(STATUS),
               (0b01, false) if self.bits(30, 2) == 3 => 0,
               (0b01, false) => self.mask(RD),
               _ if self.bits(22, 2) == 0 && !self.is(0x20_0C00, 0x20_0000) => 0,
               _ => self.mask(RD),
            }
         },
         _ if self.is(0x5F20_FC00, 0x1E20_0000) && !matches!(self.bits(16, 3), 2 | 3 | 7) => {
            self.mask(RD)
         },
         _ => 0,
      }
   }
}
