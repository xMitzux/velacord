use phoenix_hook::image::Image;

use crate::index::op::{
   Native,
   Op,
   PAIR_REACH,
   Reg,
   Step,
   Value,
};

const SP: Reg = 13;
const PC: Reg = 15;
const RETURN: u32 = 0x4770;

pub(super) fn decode(image: &Image<'_>, code: &[u8], start: usize, steps: &mut Vec<Step>) {
   const FIRST_WIDE: u32 = 0xE800;
   let halves = code.as_chunks::<2>().0;
   let mut halves = halves
      .iter()
      .map(|half| u32::from(u16::from_le_bytes(*half)));
   let mut known = Known::default();
   let mut at = start;
   steps.reserve(halves.len());
   while let Some(first) = halves.next() {
      let second = if first < FIRST_WIDE {
         None
      } else if let Some(second) = halves.next() {
         Some(second)
      } else {
         return;
      };
      let mut reader = Reader {
         image,
         known: &mut known,
         pc: low(at).wrapping_add(4),
         moved: None,
      };
      let (op, writes, native, len) = match second {
         Some(second) => {
            let insn = Wide(first, second);
            (reader.wide(insn), insn.writes(), first << 16 | second, 4)
         },
         None => (reader.narrow(first), narrow_writes(first), first, 2),
      };
      let writeback = reader.moved;
      known.passed += 1;
      steps.push(Step {
         at,
         len,
         op,
         writeback,
         writes: (writes | set_by(op)) & !(1 << SP | 1 << PC),
         native: Native::Thumb(native),
      });
      at += usize::from(len);
   }
}

const fn low(address: usize) -> u32 {
   let [first, second, third, fourth, ..] = address.to_le_bytes();
   u32::from_le_bytes([first, second, third, fourth])
}

const fn wide_enough(address: u32) -> usize {
   address as usize
}

const fn bits(word: u32, from: u32, count: u32) -> u32 {
   word >> from & ((1 << count) - 1)
}

const fn reg(word: u32, from: u32, count: u32) -> Reg {
   bits(word, from, count).to_le_bytes()[0]
}

const fn signed(word: u32, count: u32) -> i32 {
   let spare = 32 - count;
   (word << spare).cast_signed() >> spare
}

const fn by(number: u32, up: bool) -> isize {
   let number = wide_enough(number).cast_signed();
   if up { number } else { -number }
}

const fn set_by(op: Op) -> u32 {
   match op {
      Op::Imm { reg, .. }
      | Op::Addr { reg, .. }
      | Op::Offset { reg, .. }
      | Op::Load { reg, .. }
      | Op::LoadIndexed { reg, .. }
      | Op::Move { dst: reg, .. } => 1 << reg,
      Op::LoadPair {
         regs: [first, second],
         ..
      } => 1 << first | 1 << second,
      _ => 0,
   }
}

const fn expand(imm12: u32) -> u32 {
   let byte = imm12 & 0xFF;
   match imm12 >> 8 {
      0 => byte,
      1 => byte * 0x0001_0001,
      2 => byte * 0x0100_0100,
      3 => byte * 0x0101_0101,
      _ => (byte | 0x80).rotate_right(imm12 >> 7),
   }
}

#[derive(Default)]
struct Known {
   passed:  usize,
   numbers: [Option<(usize, u32)>; 16],
}

impl Known {
   const fn set(&mut self, reg: Reg, number: u32) {
      self.numbers[reg as usize] = Some((self.passed, number));
   }

   fn get(&self, reg: Reg) -> Option<u32> {
      let (set, number) = self.numbers[usize::from(reg)]?;
      (self.passed - set <= PAIR_REACH).then_some(number)
   }
}

struct Reader<'r> {
   image: &'r Image<'r>,
   known: &'r mut Known,
   pc:    u32,
   moved: Option<(Reg, isize)>,
}

impl Reader<'_> {
   const fn target(&self, offset: i32) -> usize {
      wide_enough(self.pc.wrapping_add_signed(offset))
   }

   const fn number(&mut self, reg: Reg, number: u32) -> Op {
      self.known.set(reg, number);
      Op::Imm {
         reg,
         value: number as u64,
      }
   }

   fn literal(&mut self, reg: Reg, offset: u32, up: bool) -> Op {
      let from = self.pc & !3;
      let target = wide_enough(if up { from + offset } else { from - offset });
      if let Some(number) = self.image.read_u32(target) {
         self.known.set(reg, number);
      }
      Op::Global {
         target,
         store: false,
      }
   }

   const fn moves_sp(&mut self, words: u32, up: bool) -> Op {
      self.moved = Some((SP, by(4 * words, up)));
      Op::Other
   }

   fn narrow(&mut self, insn: u32) -> Op {
      let (low, next, high) = (reg(insn, 0, 3), reg(insn, 3, 3), reg(insn, 8, 3));
      let (byte, slot) = (insn & 0xFF, 4 * (insn & 0xFF));
      match insn >> 11 {
         0b0_0100 => self.number(high, byte),
         0b0_0101 => {
            Op::Cmp {
               reg:   high,
               value: u64::from(byte),
            }
         },
         0b0_1000 => self.high_registers(insn),
         0b0_1001 => self.literal(high, slot, true),
         0b0_1010 | 0b0_1011 if let Some(size) = indexed_size(insn) => {
            Op::LoadIndexed {
               reg: low,
               base: next,
               index: reg(insn, 6, 3),
               scale: 1,
               offset: 0,
               size,
            }
         },
         kind @ 0b0_1100..=0b1_0001 => {
            let size = [4, 1, 2][wide_enough(kind >> 1) - 6];
            let offset = by(bits(insn, 6, 5) * u32::from(size), true);
            if kind & 1 == 0 {
               Op::Store {
                  value: Value::Reg(low),
                  base: next,
                  offset,
                  size,
               }
            } else {
               Op::Load {
                  reg: low,
                  base: next,
                  offset,
                  size,
               }
            }
         },
         0b1_0010 => {
            Op::Store {
               value:  Value::Reg(high),
               base:   SP,
               offset: by(slot, true),
               size:   4,
            }
         },
         0b1_0011 => {
            Op::Load {
               reg:    high,
               base:   SP,
               offset: by(slot, true),
               size:   4,
            }
         },
         0b1_0110 | 0b1_0111 => self.stack_or_skip(insn),
         0b1_1010 | 0b1_1011 if bits(insn, 9, 3) != 0b111 => {
            Op::Branch(self.target(signed(byte << 1, 9)))
         },
         0b1_1100 => Op::Jump(self.target(signed(bits(insn, 0, 11) << 1, 12))),
         _ => Op::Other,
      }
   }

   fn high_registers(&self, insn: u32) -> Op {
      const FROM_PC: u32 = 15;
      let reg = reg(insn, 0, 3) | reg(insn, 7, 1) << 3;
      let from = self::reg(insn, 3, 4);
      match bits(insn, 8, 3) {
         0b100 if u32::from(from) == FROM_PC => {
            self.known.get(reg).map_or(Op::Other, |offset| {
               let target = wide_enough(offset.wrapping_add(self.pc));
               Op::Addr { reg, target }
            })
         },
         0b100 => {
            self.known.get(from).map_or(Op::Other, |number| {
               Op::Offset {
                  reg,
                  base: reg,
                  offset: by(number, true),
               }
            })
         },
         0b110 => {
            Op::Move {
               dst: reg,
               src: from,
            }
         },
         _ if insn == RETURN => Op::Ret,
         _ => Op::Other,
      }
   }

   const fn stack_or_skip(&mut self, insn: u32) -> Op {
      let pushed = (insn & 0x1FF).count_ones();
      match bits(insn, 8, 4) {
         0b0000 => {
            let offset = by(4 * bits(insn, 0, 7), bits(insn, 7, 1) == 0);
            Op::Offset {
               reg: SP,
               base: SP,
               offset,
            }
         },
         0b0100 | 0b0101 => self.moves_sp(pushed, false),
         0b1100 => self.moves_sp(pushed, true),
         0b1101 => Op::Ret,
         0b0001 | 0b0011 | 0b1001 | 0b1011 => {
            let skipped = bits(insn, 9, 1) << 6 | bits(insn, 3, 5) << 1;
            Op::Branch(wide_enough(self.pc.wrapping_add(skipped)))
         },
         _ => Op::Other,
      }
   }

   fn wide(&mut self, insn: Wide) -> Op {
      let Wide(first, second) = insn;
      match first >> 8 {
         0xE8 | 0xE9 => self.wide_multiple(insn),
         0xF0..=0xF7 if second & 0x8000 != 0 => self.wide_branch(insn),
         0xF0..=0xF7 => self.wide_number(insn),
         0xF8 if (first, second) == (0xF85D, 0xFB04) => Op::Ret,
         0xF8 => self.wide_single(insn),
         _ => Op::Other,
      }
   }

   const fn wide_branch(&self, insn: Wide) -> Op {
      let Wide(first, second) = insn;
      let sign = bits(first, 10, 1);
      let (one, two) = (bits(second, 13, 1), bits(second, 11, 1));
      let end = bits(second, 0, 11) << 1;
      let far = sign << 24
         | (one ^ sign ^ 1) << 23
         | (two ^ sign ^ 1) << 22
         | bits(first, 0, 10) << 12
         | end;
      let near = sign << 20 | two << 19 | one << 18 | bits(first, 0, 6) << 12 | end;
      let (far, near) = (signed(far, 25), signed(near, 21));
      match (bits(second, 14, 1), bits(second, 12, 1)) {
         (1, 1) => Op::Call(self.target(far)),
         (1, _) if second & 1 == 0 => {
            Op::Call(wide_enough((self.pc & !3).wrapping_add_signed(far)))
         },
         (0, 1) => Op::Jump(self.target(far)),
         (0, _) if bits(first, 7, 3) != 7 => Op::Branch(self.target(near)),
         _ => Op::Other,
      }
   }

   fn wide_number(&mut self, insn: Wide) -> Op {
      const PC_BASE: u32 = 15;
      const FLAGS: u32 = 1;
      let Wide(first, second) = insn;
      let (into, base) = (insn.third(), bits(first, 0, 4));
      let imm12 = bits(first, 10, 1) << 11 | bits(second, 12, 3) << 8 | second & 0xFF;
      let imm16 = base << 12 | imm12;
      let sets_flags = bits(first, 4, 1) == FLAGS;
      let moves = into == SP && base == u32::from(SP);
      let sp = |number: u32, up: bool| {
         Op::Offset {
            reg:    SP,
            base:   SP,
            offset: by(number, up),
         }
      };
      match (bits(first, 9, 1), bits(first, 5, 4)) {
         (0, 0b0010) if base == PC_BASE => self.number(into, expand(imm12)),
         (0, 0b0011) if base == PC_BASE => self.number(into, !expand(imm12)),
         (0, 0b1101) if sets_flags && into == PC => {
            Op::Cmp {
               reg:   insn.base(),
               value: u64::from(expand(imm12)),
            }
         },
         (0, 0b1000) if moves => sp(expand(imm12), true),
         (0, 0b1101) if moves => sp(expand(imm12), false),
         (1, 0b0000) if moves && !sets_flags => sp(imm12, true),
         (1, 0b0101) if moves && !sets_flags => sp(imm12, false),
         (1, 0b0010) if !sets_flags => self.number(into, imm16),
         (1, 0b0110) if !sets_flags => {
            let low = self.known.get(into).unwrap_or(0) & 0xFFFF;
            self.number(into, low | imm16 << 16)
         },
         _ => Op::Other,
      }
   }

   const fn wide_multiple(&mut self, insn: Wide) -> Op {
      const POP: u32 = 0xE8BD;
      const PUSH: u32 = 0xE92D;
      let Wide(first, second) = insn;
      let (before, up, back) = (bits(first, 8, 1), bits(first, 7, 1), bits(first, 5, 1));
      let base = insn.base();
      match first {
         POP if second >> PC & 1 == 1 => return Op::Ret,
         POP | PUSH => return self.moves_sp(second.count_ones(), first == POP),
         _ if bits(first, 6, 1) == 0 => return Op::Other,
         _ if before == 0 && back == 0 => {
            return if up == 0 {
               Op::Atomic { base, offset: 0 }
            } else {
               Op::Other
            };
         },
         _ if base == PC => return Op::Other,
         _ => {},
      }
      let by = by(4 * (second & 0xFF), up == 1);
      if back == 1 {
         self.moved = Some((base, by));
      }
      let offset = if before == 1 { by } else { 0 };
      let regs = [insn.target(), insn.third()];
      if insn.loads() {
         Op::LoadPair {
            regs,
            base,
            offset,
            size: 4,
         }
      } else {
         Op::StorePair {
            values: regs,
            base,
            offset,
            size: 4,
         }
      }
   }

   fn wide_single(&mut self, insn: Wide) -> Op {
      let Wide(first, second) = insn;
      let (scale, far) = (bits(first, 5, 2), bits(first, 7, 1) == 1);
      let (reg, base) = (insn.target(), insn.base());
      if first & 0xFF7F == 0xF85F {
         return self.literal(reg, second & 0xFFF, far);
      }
      let size = 1 << scale;
      let access = |offset: isize| {
         if insn.loads() {
            Op::Load {
               reg,
               base,
               offset,
               size,
            }
         } else {
            Op::Store {
               value: Value::Reg(reg),
               base,
               offset,
               size,
            }
         }
      };
      if far {
         let known = scale < 3;
         return if known {
            access(by(second & 0xFFF, true))
         } else {
            Op::Other
         };
      }
      if base == PC {
         return Op::Other;
      }
      if bits(second, 11, 1) == 0 {
         let plain = insn.loads() && scale < 3 && bits(second, 6, 5) == 0;
         let scale = 1 << bits(second, 4, 2);
         let index = self::reg(second, 0, 4);
         let load = Op::LoadIndexed {
            reg,
            base,
            index,
            scale,
            offset: 0,
            size,
         };
         return if plain { load } else { Op::Other };
      }
      let [before, up, back] = [10, 9, 8].map(|at| bits(second, at, 1) == 1);
      if before && up && !back {
         return Op::Other;
      }
      let by = by(second & 0xFF, up);
      if back {
         self.moved = Some((base, by));
      }
      access(if before { by } else { 0 })
   }
}

const fn indexed_size(insn: u32) -> Option<u8> {
   match bits(insn, 9, 3) {
      3 | 6 => Some(1),
      4 => Some(4),
      5 | 7 => Some(2),
      _ => None,
   }
}

const fn narrow_writes(insn: u32) -> u32 {
   let (low, high) = (1 << bits(insn, 0, 3), 1 << bits(insn, 8, 3));
   match insn >> 8 {
      0x44 if bits(insn, 7, 1) == 1 => low << 8,
      0x40..=0x43 if matches!(bits(insn, 6, 4), 8 | 10 | 11) => 0,
      0x00..=0x1F | 0x40..=0x44 | 0xB2 | 0xBA => low,
      0x20..=0x27 | 0x30..=0x3F | 0x48..=0x4F | 0xA0..=0xAF => high,
      0xBC | 0xBD | 0xC8..=0xCF => insn & 0xFF,
      _ => 0,
   }
}

#[derive(Clone, Copy)]
struct Wide(u32, u32);

impl Wide {
   const fn base(self) -> Reg {
      reg(self.0, 0, 4)
   }

   const fn target(self) -> Reg {
      reg(self.1, 12, 4)
   }

   const fn third(self) -> Reg {
      reg(self.1, 8, 4)
   }

   const fn loads(self) -> bool {
      bits(self.0, 4, 1) == 1
   }

   const fn writes(self) -> u32 {
      let Self(first, second) = self;
      let (target, third) = (1 << self.target(), 1 << self.third());
      match first >> 8 {
         0xF0..=0xF7 if second & 0x8000 == 0 => third,
         0xEA | 0xEB => third,
         0xFA if second >> 12 == 0xF => third,
         0xFB if first & 0x80 == 0 => third,
         0xFB => third | target,
         0xF8 if first & 0x7F == 0x5F => target,
         0xE8 | 0xE9 if first & 0x50 == 0x10 => second,
         _ => 0,
      }
   }
}
