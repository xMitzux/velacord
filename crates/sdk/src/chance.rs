use crate::desktop;

const STOCK: u32 = 256;
const DRAWN: usize = 8;

#[derive(Default)]
pub struct Dice(Vec<u8>);

impl Dice {
   pub fn below(&mut self, limit: u64) -> u64 {
      if self.0.len() < DRAWN {
         self.0 = desktop::random(STOCK);
      }
      let rest = self.0.len().saturating_sub(DRAWN);
      let drawn = self.0.split_off(rest);
      let number = drawn
         .into_iter()
         .fold(0, |number, byte| (number << 8) | u64::from(byte));
      number.checked_rem(limit).unwrap_or(0)
   }

   pub fn one_in(&mut self, times: u64) -> bool {
      self.below(times) == 0
   }

   pub fn place_in<T>(&mut self, list: &[T]) -> usize {
      self.below(list.len() as u64) as usize
   }

   pub fn pick<'list, T>(&mut self, list: &'list [T]) -> Option<&'list T> {
      list.get(self.place_in(list))
   }
}
