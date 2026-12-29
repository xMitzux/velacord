type Reg = u32;

pub const NOP: u32 = 0xD503_201F;

#[derive(Default)]
pub struct Code {
   words:   Vec<u32>,
   numbers: Vec<(usize, usize)>,
}

impl Code {
   pub const fn len(&self) -> usize {
      self.words.len()
   }

   pub fn change(&mut self, at: usize, bits: u32) {
      self.words[at] |= bits;
   }

   pub fn word(&mut self, word: u32) -> &mut Self {
      self.words.push(word);
      self
   }

   pub fn number(&mut self, register: Reg, number: usize) -> &mut Self {
      self.numbers.push((self.words.len(), number));
      self.word(0x5800_0000 | register)
   }

   pub fn call_to(&mut self, register: Reg) -> &mut Self {
      self.word(0xD63F_0000 | register << 5)
   }

   pub fn jump_to(&mut self, register: Reg) -> &mut Self {
      self.word(0xD61F_0000 | register << 5)
   }

   pub fn finish(&mut self) -> Vec<u8> {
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
