pub struct Dice(u64);

impl Dice {
   pub const fn new(seed: u64) -> Self {
      Self(seed ^ 0x9E37_79B9_7F4A_7C15)
   }

   pub fn next(&mut self) -> u64 {
      self.0 ^= self.0 << 13;
      self.0 ^= self.0 >> 7;
      self.0 ^= self.0 << 17;
      self.0
   }

   pub fn below(&mut self, limit: u64) -> u64 {
      if limit == 0 { 0 } else { self.next() % limit }
   }
}
