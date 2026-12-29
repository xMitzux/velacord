pub use crate::raw::velacord::api::wire::{
   State,
   Watch,
   repeat,
};
use crate::{
   Trouble,
   raw::velacord::api::wire,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Op {
   Heartbeat,
   Presence,
   Voice,
   Members,
}

const NUMBERS: [(Op, u32); 4] = [
   (Op::Heartbeat, 1),
   (Op::Presence, 3),
   (Op::Voice, 4),
   (Op::Members, 8),
];

impl Op {
   #[must_use]
   pub const fn number(self) -> u32 {
      NUMBERS[self as usize].1
   }

   #[must_use]
   pub fn of(number: u32) -> Option<Self> {
      let known = NUMBERS.iter().find(|(_, known)| *known == number);
      known.map(|(op, _)| *op)
   }
}

pub fn follow(tag: impl Into<u32>, op: Op) -> Result<Watch, Trouble> {
   wire::follow(tag.into(), op.number())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn ops_and_numbers_belong_together() {
      for (op, number) in NUMBERS {
         assert_eq!(op.number(), number);
         assert_eq!(Op::of(number), Some(op));
      }
      assert_eq!(Op::of(2), None);
   }
}
