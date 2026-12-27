use std::sync::{
   Mutex,
   PoisonError,
};

use crate::process;

const BLOCK: usize = 0x4000;
const ALIGNMENT: usize = 16;

static BLOCKS: Mutex<Vec<Block>> = Mutex::new(Vec::new());

struct Block {
   free: usize,
   end:  usize,
}

impl Block {
   fn take(&mut self, len: usize) -> Option<usize> {
      let at = self.free;
      let free = (at + len).next_multiple_of(ALIGNMENT);
      (free <= self.end).then(|| self.free = free)?;
      Some(at)
   }
}

pub fn store(code: &[u8]) -> Option<usize> {
   let at = room(code.len(), |_| true, |len| process::runnable(None, len))?;
   unsafe { process::write_new_code(at, code) };
   Some(at)
}

#[cfg(x86_desktop)]
pub fn room_near(next: usize, below: usize, len: usize) -> Option<usize> {
   const STEP: usize = 0x1_0000;
   const REACH: usize = 0x7000_0000;

   let reaches = |at: usize| next.abs_diff(at) < REACH;
   let below = below.min(next) / STEP * STEP;
   let new_block = |len: usize| {
      let places = (1..).map_while(|step| below.checked_sub(step * STEP));
      places.take_while(|at| reaches(*at)).find_map(|at| {
         let block = process::runnable(Some(at), len)?;
         if !reaches(block) {
            process::give_back(block, len);
            return None;
         }
         Some(block)
      })
   };
   room(len, reaches, new_block)
}

fn room(
   len: usize,
   fits: impl Fn(usize) -> bool,
   new_block: impl Fn(usize) -> Option<usize>,
) -> Option<usize> {
   let mut blocks = BLOCKS.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(at) = blocks.iter_mut().filter(|block| fits(block.free)).find_map(|block| block.take(len)) {
      return Some(at);
   }
   let size = len.next_multiple_of(BLOCK);
   let free = new_block(size)?;
   let mut block = Block { free, end: free + size };
   let at = block.take(len);
   blocks.push(block);
   at
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn pieces_of_code_share_a_block() {
      let written = |at: usize| unsafe { std::slice::from_raw_parts(at as *const u8, 5) };
      let (one, two) = (store(&[1; 5]).unwrap(), store(&[2; 5]).unwrap());
      assert_eq!((one % ALIGNMENT, two % ALIGNMENT), (0, 0));
      assert_eq!((written(one), written(two)), (&[1; 5][..], &[2; 5][..]));
      assert!(store(&vec![3; BLOCK + 1]).is_some());
   }

   #[cfg(x86_desktop)]
   #[test]
   fn near_code_is_within_reach_of_a_jump() {
      let here = near_code_is_within_reach_of_a_jump as *const () as usize;
      for size in [20, 40, BLOCK - 8, 30] {
         let at = room_near(here, here, size).unwrap();
         assert!(i32::try_from(here.abs_diff(at)).is_ok(), "{at:#x} from {here:#x}");
      }
   }
}
