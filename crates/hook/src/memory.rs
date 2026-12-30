use std::{
   sync::{
      Mutex,
      PoisonError,
      atomic::{
         AtomicU64,
         AtomicUsize,
         Ordering,
      },
   },
};

use crate::{
   Error,
   image::Image,
   opening::JUMP,
   process,
};

const WORD: usize = size_of::<usize>();

static TAKE_TURNS: Mutex<()> = Mutex::new(());

pub unsafe fn exchange_words(writes: &[(usize, usize)]) -> Result<Vec<usize>, Error> {
   let page = process::page_size();
   let mut pages: Vec<usize> = writes.iter().map(|(slot, _)| slot - slot % page).collect();
   pages.sort_unstable();
   pages.dedup();
   let mut before = Vec::with_capacity(writes.len());

   let _turn = TAKE_TURNS.lock().unwrap_or_else(PoisonError::into_inner);
   let open = process::Writable::open(&pages, page)?;
   before.extend(writes.iter().map(|&(slot, value)| {
      let slot = unsafe { AtomicUsize::from_ptr(slot as *mut usize) };
      slot.swap(value, Ordering::AcqRel)
   }));
   drop(open);
   Ok(before)
}

pub struct Patch {
   pub at:    usize,
   pub code:  [u8; JUMP],
   pub steps: Vec<(usize, usize)>,
}

impl Patch {
   unsafe fn write(&self) {
      for (at, byte) in (self.at..).zip(self.code) {
         unsafe { (at as *mut u8).write_volatile(byte) };
      }
      process::code_changed(self.at, JUMP);
   }

   unsafe fn write_at_once(&self) -> bool {
      let word = self.at - self.at % size_of::<u64>();
      let from = self.at - word;
      let Some(end) = self.steps.is_empty().then_some(from + JUMP).filter(|end| *end <= size_of::<u64>()) else {
         return false;
      };
      let word = unsafe { AtomicU64::from_ptr(word as *mut u64) };
      let mut bytes = word.load(Ordering::Acquire).to_ne_bytes();
      bytes[from..end].copy_from_slice(&self.code);
      word.store(u64::from_ne_bytes(bytes), Ordering::SeqCst);
      process::code_changed(self.at, JUMP);
      true
   }
}

pub unsafe fn place(patches: &[Patch]) -> Result<(), Error> {
   let Some(first) = patches.first() else {
      return Ok(());
   };
   let page = process::page_size();
   let touched = |patch: &Patch| [patch.at, patch.at + JUMP - 1].map(|at| at - at % page);
   let mut pages: Vec<usize> = patches.iter().flat_map(touched).collect();
   pages.sort_unstable();
   pages.dedup();
   let steps: Vec<(usize, usize)> = patches.iter().flat_map(|patch| patch.steps.iter().copied()).collect();

   let _turn = TAKE_TURNS.lock().unwrap_or_else(PoisonError::into_inner);
   let open = process::Writable::open(&pages, page)?;
   if patches.len() > 1 || !unsafe { first.write_at_once() } {
      let write = || patches.iter().for_each(|patch| unsafe { patch.write() });
      let still = open.with_others_still(&steps, write);
      still.map_err(|source| Error::Protect { addr: first.at, source })?;
   }
   Ok(())
}

impl Image<'static> {
   pub unsafe fn exchange_words(&self, writes: &[(usize, usize)]) -> Result<Vec<usize>, Error> {
      unsafe { exchange_words(writes) }
   }

   pub unsafe fn write_code(&self, addr: usize, code: &[u8]) -> Result<(), Error> {
      let end = addr + code.len();
      let first = addr - addr % WORD;
      let mut around = Vec::with_capacity(code.len() + 2 * WORD);
      for word in (first..end).step_by(WORD) {
         around.extend_from_slice(self.read(word, WORD).ok_or(Error::Unmapped { addr: word })?);
      }
      around[addr - first..end - first].copy_from_slice(code);

      let words = around.as_chunks::<WORD>().0.iter().map(|word| usize::from_le_bytes(*word));
      let writes: Vec<(usize, usize)> = (first..end).step_by(WORD).zip(words).collect();
      unsafe { self.exchange_words(&writes) }?;
      process::code_changed(addr, code.len());
      Ok(())
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn read_only_words_are_swapped_and_stay_read_only() {
      static WORDS: [usize; 1024] = [7; 1024];
      let slots = [3, 900].map(|at| (&raw const WORDS[at]).addr());
      let read = || slots.map(|slot| unsafe { (slot as *const usize).read_volatile() });
      assert_eq!(read(), [7, 7]);
      assert_eq!(unsafe { exchange_words(&[(slots[0], 1), (slots[1], 2)]) }.unwrap(), [7, 7]);
      assert_eq!(read(), [1, 2]);
      assert_eq!(unsafe { exchange_words(&[(slots[1], 7), (slots[0], 7)]) }.unwrap(), [2, 1]);
      assert_eq!(read(), [7, 7]);
      assert_eq!(unsafe { exchange_words(&[]) }.unwrap(), []);
      assert!(unsafe { exchange_words(&[(0x10, 1)]) }.is_err(), "nothing is mapped there");
   }

   #[test]
   fn new_code_runs_at_once() {
      #[inline(never)]
      extern "C" fn answer() -> u32 {
         std::hint::black_box(1)
      }
      let call = std::hint::black_box(answer as extern "C" fn() -> u32);
      let at = call as usize;
      let images = unsafe { Image::loaded() };
      let image = images.iter().find(|image| image.is_made_of_code(at)).unwrap();
      let two: &[u8] = if cfg!(target_arch = "aarch64") {
         &[0x40, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6]
      } else {
         &[0xB8, 2, 0, 0, 0, 0xC3]
      };
      assert_eq!(call(), 1);
      let before = image.read(at, two.len()).unwrap().to_vec();
      unsafe { image.write_code(at, two) }.unwrap();
      assert_eq!(call(), 2);
      unsafe { image.write_code(at, &before) }.unwrap();
      assert_eq!(call(), 1);
   }
}
