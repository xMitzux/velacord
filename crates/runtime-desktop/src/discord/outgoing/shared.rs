use std::{
   mem,
   ptr,
   sync::atomic::{
      self,
      AtomicUsize,
      Ordering,
   },
};

use phoenix_sigs::locate::http::arc_inner_size;

use crate::discord::memory::{
   self,
   ObjectTable,
};

const WORD: usize = size_of::<usize>();
const MOST_OWNERS: usize = usize::MAX / 4;

pub fn data_offset(align: usize) -> usize {
   (2 * WORD).next_multiple_of(align.max(1))
}

pub const fn counter(address: usize) -> &'static AtomicUsize {
   unsafe { &*ptr::with_exposed_provenance(address) }
}

pub struct Shared {
   pub inner: usize,
   table:     usize,
}

impl Shared {
   pub unsafe fn join(inner: usize, table: usize) -> Option<Self> {
      let is_place = |address: usize| address != 0 && address.is_multiple_of(WORD);
      if !is_place(inner) || !is_place(table) {
         return None;
      }
      let owners = counter(inner);
      if owners.fetch_add(1, Ordering::Relaxed) > MOST_OWNERS {
         owners.fetch_sub(1, Ordering::Relaxed);
         return None;
      }
      Some(Self { inner, table })
   }

   pub fn again(&self) -> Option<Self> {
      unsafe { Self::join(self.inner, self.table) }
   }

   const fn table(&self) -> ObjectTable {
      unsafe { ObjectTable::at(ptr::with_exposed_provenance(self.table)) }
   }

   pub fn data(&self) -> usize {
      self.inner + data_offset(self.table().align)
   }

   pub const fn hand_over(self) {
      mem::forget(self);
   }
}

fn was_last(count: usize) -> bool {
   let last = counter(count).fetch_sub(1, Ordering::Release) == 1;
   if last {
      atomic::fence(Ordering::Acquire);
   }
   last
}

impl Drop for Shared {
   fn drop(&mut self) {
      if !was_last(self.inner) {
         return;
      }
      let table = self.table();
      unsafe { table.end(ptr::with_exposed_provenance_mut(self.data())) };
      if was_last(self.inner + WORD)
         && let Some(bytes) = arc_inner_size(table.size, table.align)
      {
         let block = ptr::with_exposed_provenance_mut(self.inner);
         unsafe { memory::free(block, bytes, table.align.max(WORD)) };
      }
   }
}

#[cfg(test)]
mod tests {
   use std::ffi::c_void;

   use super::*;

   static ENDED: AtomicUsize = AtomicUsize::new(0);

   unsafe fn end(_: *mut c_void) {
      ENDED.fetch_add(1, Ordering::SeqCst);
   }

   #[test]
   fn owners_are_counted_as_discord_counts_them() {
      let table = [(end as *const ()).expose_provenance(), 8, 8];
      let table = table.as_ptr().expose_provenance();
      let inner = [1, 1, 7].map(AtomicUsize::new);
      let address = inner.as_ptr().expose_provenance();
      let owners = || inner[0].load(Ordering::SeqCst);
      let first = unsafe { Shared::join(address, table) }.unwrap();
      let second = first.again().unwrap();
      assert_eq!(owners(), 3);
      assert_eq!(second.data(), address + 2 * WORD);
      drop((first, second));
      assert_eq!((owners(), ENDED.load(Ordering::SeqCst)), (1, 0));
      drop(Shared {
         inner: address,
         table,
      });
      assert_eq!((owners(), ENDED.load(Ordering::SeqCst)), (0, 1));
      assert_eq!(inner[1].load(Ordering::SeqCst), 0);
   }

   #[test]
   fn odd_addresses_and_counts_are_refused() {
      let inner = [usize::MAX / 2, 1, 0].map(AtomicUsize::new);
      let address = inner.as_ptr().expose_provenance();
      for (inner, table) in [
         (0, 8),
         (address + 1, 8),
         (address, 0),
         (address, 9),
         (address, 8),
      ] {
         assert!(unsafe { Shared::join(inner, table) }.is_none());
      }
      assert_eq!(inner[0].load(Ordering::SeqCst), usize::MAX / 2);
   }

   #[test]
   fn data_lies_behind_both_counts() {
      for (align, offset) in [(0, 16), (1, 16), (8, 16), (16, 16), (32, 32), (64, 64)] {
         assert_eq!(data_offset(align), offset);
      }
   }
}
