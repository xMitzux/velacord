type Reg = u32;

const FRAME: Reg = 29;
const RETURN: Reg = 30;
const STACK: Reg = 31;
const SCRATCH: Reg = 16;
const RESULT: Reg = 8;
const NOP: u32 = 0xD503_201F;

const STORE_PAIR: u32 = 0xA900_0000;
const LOAD_PAIR: u32 = 0xA940_0000;
const STORE_VECTORS: u32 = 0xAD00_0000;
const LOAD_VECTORS: u32 = 0xAD40_0000;
const PUSH_PAIR: u32 = 0xA980_0000;
const POP_PAIR: u32 = 0xA8C0_0000;
const LOAD: u32 = 0xF940_0000;
const STORE: u32 = 0xF900_0000;

#[derive(Default)]
struct Code {
   words:   Vec<u32>,
   numbers: Vec<(usize, usize)>,
}

impl Code {
   fn word(&mut self, word: u32) -> &mut Self {
      self.words.push(word);
      self
   }

   fn mov(&mut self, to: Reg, from: Reg) -> &mut Self {
      self.word(0xAA00_03E0 | from << 16 | to)
   }

   fn add(&mut self, to: Reg, from: Reg, bytes: u32) -> &mut Self {
      self.word(0x9100_0000 | bytes << 10 | from << 5 | to)
   }

   fn grow_stack(&mut self, bytes: u32) -> &mut Self {
      self.word(0xD100_0000 | bytes << 10 | STACK << 5 | STACK)
   }

   fn single(&mut self, kind: u32, register: Reg, base: Reg, at: u32) -> &mut Self {
      self.word(kind | at / 8 << 10 | base << 5 | register)
   }

   fn pair(&mut self, kind: u32, registers: [Reg; 2], at: i32) -> &mut Self {
      let step = if matches!(kind, STORE_VECTORS | LOAD_VECTORS) { 16 } else { 8 };
      let at = (at / step).cast_unsigned() & 0x7F;
      self.word(kind | at << 15 | registers[1] << 10 | STACK << 5 | registers[0])
   }

   fn number(&mut self, register: Reg, number: usize) -> &mut Self {
      self.numbers.push((self.words.len(), number));
      self.word(0x5800_0000 | register)
   }

   fn call(&mut self, target: usize) -> &mut Self {
      self.number(SCRATCH, target).word(0xD63F_0000 | SCRATCH << 5)
   }

   fn jump(&mut self) -> &mut Self {
      self.word(0xD61F_0000 | SCRATCH << 5)
   }

   fn ret(&mut self) -> &mut Self {
      self.word(0xD65F_0000 | RETURN << 5)
   }

   fn finish(&mut self) -> Vec<u8> {
      while !self.words.len().is_multiple_of(2) {
         self.word(NOP);
      }
      let mut pool = self.words.len();
      for (at, _) in &self.numbers {
         self.words[*at] |= ((pool - at) as u32) << 5;
         pool += 2;
      }
      let code = self.words.iter().flat_map(|word| word.to_le_bytes());
      let numbers = self.numbers.iter().flat_map(|(_, number)| (*number as u64).to_le_bytes());
      code.chain(numbers).collect()
   }
}

pub fn with_fourth_argument(detour: usize, slot: usize) -> Vec<u8> {
   let mut code = Code::default();
   code.number(3, slot).single(LOAD, 3, 3, 0);
   code.number(SCRATCH, detour).jump().finish()
}

pub fn result_pointer_first(target: usize) -> Vec<u8> {
   const KEPT: Reg = 19;
   let mut code = Code::default();
   code.pair(PUSH_PAIR, [FRAME, RETURN], -32).add(FRAME, STACK, 0);
   code.single(STORE, KEPT, STACK, 16).mov(KEPT, 0).mov(RESULT, 0);
   for register in 0..7 {
      code.mov(register, register + 1);
   }
   code.single(LOAD, 7, STACK, 32).call(target);
   code.mov(0, KEPT).single(LOAD, KEPT, STACK, 16);
   code.pair(POP_PAIR, [FRAME, RETURN], 32).ret().finish()
}

fn shift_arguments(code: &mut Code) {
   for register in (1..8).rev() {
      code.mov(register, register - 1);
   }
   code.mov(0, RESULT);
}

pub fn result_register_first(detour: usize, return_address: Option<Reg>) -> Vec<u8> {
   let mut code = Code::default();
   shift_arguments(&mut code);
   if let Some(register) = return_address {
      code.mov(register, RETURN);
   }
   code.number(SCRATCH, detour).jump().finish()
}

pub fn result_register_first_of_nine(detour: usize) -> Vec<u8> {
   let mut code = Code::default();
   code.grow_stack(32).pair(STORE_PAIR, [FRAME, RETURN], 16).add(FRAME, STACK, 16);
   code.single(STORE, 7, STACK, 0);
   shift_arguments(&mut code);
   code.call(detour).pair(LOAD_PAIR, [FRAME, RETURN], 16);
   code.add(STACK, STACK, 32).ret().finish()
}

pub fn observing(observer: usize, ctx: usize, original: usize) -> Vec<u8> {
   const NUMBERS: [[Reg; 2]; 5] = [[0, 1], [2, 3], [4, 5], [6, 7], [8, RETURN]];
   const VECTORS: [[Reg; 2]; 4] = [[0, 1], [2, 3], [4, 5], [6, 7]];
   const SIZE: u32 = 80 + 128;

   let each = |code: &mut Code, numbers: u32, vectors: u32| {
      for (registers, at) in NUMBERS.into_iter().zip((0..).step_by(16)) {
         code.pair(numbers, registers, at);
      }
      for (registers, at) in VECTORS.into_iter().zip((80..).step_by(32)) {
         code.pair(vectors, registers, at);
      }
   };
   let mut code = Code::default();
   code.grow_stack(SIZE);
   each(&mut code, STORE_PAIR, STORE_VECTORS);
   code.number(0, ctx).add(1, STACK, 0).call(observer);
   each(&mut code, LOAD_PAIR, LOAD_VECTORS);
   code.add(STACK, STACK, SIZE);
   code.number(SCRATCH, original).single(LOAD, SCRATCH, SCRATCH, 0).jump().finish()
}

#[cfg(test)]
mod tests {
   use super::*;

   fn words(code: &[u8]) -> Vec<u32> {
      code.as_chunks::<4>().0.iter().map(|word| u32::from_le_bytes(*word)).collect()
   }

   #[test]
   fn numbers_wait_behind_the_code_on_whole_words() {
      let code = with_fourth_argument(0x1122_3344_5566, 0x99);
      assert_eq!(words(&code)[..4], [0x5800_0083, 0xF940_0063, 0x5800_0090, 0xD61F_0200]);
      assert_eq!(words(&code)[4..], [0x99, 0, 0x3344_5566, 0x1122]);
      let code = Code::default().ret().number(1, 5).word(NOP).finish();
      assert_eq!(words(&code), [0xD65F_03C0, 0x5800_0061, NOP, NOP, 5, 0]);
   }

   #[test]
   fn arguments_make_room_for_the_result() {
      let code = words(&result_register_first(0x42, Some(7)));
      let moves: Vec<(u32, u32)> = code[..9].iter().map(|word| (word & 31, word >> 16 & 31)).collect();
      assert_eq!(moves, [(7, 6), (6, 5), (5, 4), (4, 3), (3, 2), (2, 1), (1, 0), (0, 8), (7, 30)]);
      assert_eq!(code[9..], [0x5800_0070, 0xD61F_0200, NOP, 0x42, 0]);
   }

   #[test]
   fn the_stack_is_back_where_it_was() {
      let codes = [result_pointer_first(1), result_register_first_of_nine(2), observing(3, 4, 5)];
      for code in codes {
         let mut depth = 0;
         for word in words(&code) {
            let imm = i64::from(word >> 10 & 0xFFF);
            depth += match word & 0xFFC0_03FF {
               0xD100_03FF => imm,
               0x9100_03FF => -imm,
               _ => 0,
            };
            let pair = i64::from(((word >> 15 & 0x7F) as i32) << 25 >> 25) * 8;
            depth -= if matches!(word & 0xFFC0_0000, PUSH_PAIR | POP_PAIR) { pair } else { 0 };
         }
         assert_eq!(depth, 0);
      }
   }
}
