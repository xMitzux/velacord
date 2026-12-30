use std::ptr;

use crate::{
   discord::{
      HostAllocCall,
      HostDeallocCall,
      allocator_of_discord,
   },
   os,
};

pub const WORD: usize = size_of::<usize>();

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
   pub cap: usize,
   pub ptr: usize,
   pub len: usize,
}

impl Parts {
   pub const fn empty(align: usize) -> Self {
      Self {
         cap: 0,
         ptr: align,
         len: 0,
      }
   }

   pub const unsafe fn at(place: *const u8) -> Self {
      unsafe { place.cast::<Self>().read_unaligned() }
   }

   pub const unsafe fn write(self, place: *mut u8) {
      unsafe { place.cast::<Self>().write_unaligned(self) }
   }

   pub fn peek(address: usize) -> Option<Self> {
      let [cap, ptr, len] = peek(address)?;
      let whole = len <= cap && isize::try_from(cap).is_ok() && (cap == 0 || ptr != 0);
      whole.then_some(Self { cap, ptr, len })
   }

   pub const fn start(self) -> *mut u8 {
      ptr::with_exposed_provenance_mut(self.ptr)
   }
}

pub fn peek<const N: usize>(address: usize) -> Option<[usize; N]> {
   let bytes = os::copy_from_process(address, N * WORD)?;
   let words = bytes.as_chunks::<WORD>().0;
   (words.len() == N).then(|| std::array::from_fn(|at| usize::from_ne_bytes(words[at])))
}

pub fn glance_at_text(address: usize, longest: usize) -> Option<String> {
   let held = Parts::peek(address)?;
   match held.len {
      0 => Some(String::new()),
      len if len <= longest => String::from_utf8(os::copy_from_process(held.ptr, len)?).ok(),
      _ => None,
   }
}

pub const unsafe fn nth_word(base: *const u8, offset: usize) -> usize {
   unsafe { base.add(offset).cast::<usize>().read_unaligned() }
}

pub const unsafe fn put_word(base: *mut u8, offset: usize, word: usize) {
   unsafe { base.add(offset).cast::<usize>().write_unaligned(word) }
}

pub const unsafe fn words_at<'a>(start: *const u8, len: usize) -> Option<&'a str> {
   if start.is_null() || len > isize::MAX as usize {
      return None;
   }
   match str::from_utf8(unsafe { std::slice::from_raw_parts(start, len) }) {
      Ok(text) => Some(text),
      Err(_) => None,
   }
}

#[derive(Clone, Copy)]
pub struct Heap {
   alloc: HostAllocCall,
   free:  HostDeallocCall,
}

impl Heap {
   pub fn discord() -> Option<Self> {
      let (alloc, free) = allocator_of_discord();
      Some(Self {
         alloc: alloc?,
         free:  free?,
      })
   }

   pub fn block(self, bytes: usize, align: usize) -> Option<*mut u8> {
      let block = unsafe { (self.alloc)(bytes, align) };
      (!block.is_null()).then_some(block)
   }

   pub unsafe fn free(self, block: *mut u8, bytes: usize, align: usize) {
      if bytes > 0 && !block.is_null() {
         unsafe { (self.free)(block, bytes, align) }
      }
   }

   pub fn copy<T: Copy>(self, items: &[T]) -> Option<Parts> {
      if items.is_empty() {
         return Some(Parts::empty(align_of::<T>()));
      }
      let block = self.block(size_of_val(items), align_of::<T>())?;
      unsafe { ptr::copy_nonoverlapping(items.as_ptr(), block.cast::<T>(), items.len()) };
      Some(Parts {
         cap: items.len(),
         ptr: block.expose_provenance(),
         len: items.len(),
      })
   }

   pub fn text(self, text: &str) -> Option<Parts> {
      self.copy(text.as_bytes())
   }

   pub unsafe fn free_text(self, text: Parts) {
      if isize::try_from(text.cap).is_ok() {
         unsafe { self.free(text.start(), text.cap, 1) }
      }
   }

   pub unsafe fn replace_text(self, place: *mut u8, text: &str) -> bool {
      let Some(fresh) = self.text(text) else {
         return false;
      };
      unsafe {
         self.free_text(Parts::at(place));
         fresh.write(place);
      }
      true
   }

   pub unsafe fn room(
      self,
      list: *mut u8,
      more: usize,
      size: usize,
      align: usize,
   ) -> Option<Parts> {
      let held = unsafe { Parts::at(list) };
      let wanted = held.len.checked_add(more)?;
      if wanted <= held.cap {
         return Some(held);
      }
      let block = self.block(wanted.checked_mul(size)?, align)?;
      let grown = Parts {
         cap: wanted,
         ptr: block.expose_provenance(),
         len: held.len,
      };
      unsafe {
         if held.cap > 0 {
            ptr::copy_nonoverlapping(held.start(), block, held.len * size);
            self.free(held.start(), held.cap * size, align);
         }
         grown.write(list);
      }
      Some(grown)
   }
}

#[cfg(test)]
pub mod tests {
   use std::{
      alloc::{
         Layout,
         alloc,
         dealloc,
      },
      cell::Cell,
   };

   use super::*;

   thread_local! {
      static OPEN: Cell<isize> = const { Cell::new(0) };
   }

   pub unsafe extern "C" fn take(bytes: usize, align: usize) -> *mut u8 {
      OPEN.set(OPEN.get() + bytes.cast_signed());
      unsafe { alloc(Layout::from_size_align(bytes, align).unwrap()) }
   }

   pub unsafe extern "C" fn give(block: *mut u8, bytes: usize, align: usize) {
      OPEN.set(OPEN.get() - bytes.cast_signed());
      unsafe { dealloc(block, Layout::from_size_align(bytes, align).unwrap()) }
   }

   unsafe extern "C" fn full(_: usize, _: usize) -> *mut u8 {
      ptr::null_mut()
   }

   pub const fn heap() -> Heap {
      Heap {
         alloc: take,
         free:  give,
      }
   }

   pub const fn full_heap() -> Heap {
      Heap {
         alloc: full,
         free:  give,
      }
   }

   pub fn open_bytes() -> isize {
      OPEN.get()
   }

   fn place(parts: &mut Parts) -> *mut u8 {
      (&raw mut *parts).cast()
   }

   #[test]
   fn a_text_is_replaced_and_the_old_one_given_back() {
      let mut held = heap().text("before").unwrap();
      assert!(unsafe { heap().replace_text(place(&mut held), "now") });
      assert_eq!(
         glance_at_text((&raw const held).expose_provenance(), 32).as_deref(),
         Some("now")
      );
      assert_eq!(open_bytes(), 3);
      assert!(!unsafe { full_heap().replace_text(place(&mut held), "lost") });
      assert_eq!(unsafe { words_at(held.start(), held.len) }, Some("now"));
      unsafe { heap().free_text(held) };
      assert_eq!(open_bytes(), 0);
   }

   #[test]
   fn an_empty_text_takes_no_memory() {
      assert_eq!(heap().text(""), Some(Parts::empty(1)));
      assert_eq!(full_heap().text(""), Some(Parts::empty(1)));
      assert_eq!(full_heap().text("a"), None);
   }

   #[test]
   fn a_list_only_moves_when_it_is_full() {
      let mut list = heap().copy(&[1_u64, 2]).unwrap();
      let before = list;
      unsafe {
         let same = heap().room(place(&mut list), 0, 8, 8).unwrap();
         assert_eq!(same, before);
         assert!(full_heap().room(place(&mut list), 1, 8, 8).is_none());
         assert_eq!(list, before);
         let grown = heap().room(place(&mut list), 2, 8, 8).unwrap();
         assert_eq!((grown.cap, grown.len), (4, 2));
         assert_eq!(list, grown);
         assert_eq!(grown.start().cast::<[u64; 2]>().read(), [1, 2]);
         assert_eq!(open_bytes(), 32);
         heap().free(grown.start(), 32, 8);
      }
      let mut empty = Parts::empty(8);
      let first = unsafe { heap().room(place(&mut empty), 1, 8, 8) }.unwrap();
      assert_eq!((first.cap, first.len), (1, 0));
      unsafe { heap().free(first.start(), 8, 8) };
      assert_eq!(open_bytes(), 0);
   }

   #[test]
   fn memory_is_only_read_as_whole_strings() {
      let address = |parts: &Parts| (&raw const *parts).expose_provenance();
      let text = "-12";
      let whole = Parts {
         cap: 8,
         ptr: text.as_ptr().expose_provenance(),
         len: 3,
      };
      assert_eq!(glance_at_text(address(&whole), 32).as_deref(), Some(text));
      assert_eq!(glance_at_text(address(&whole), 2), None);
      let longer_than_its_room = Parts { cap: 1, ..whole };
      assert_eq!(Parts::peek(address(&longer_than_its_room)), None);
      let nowhere = Parts { ptr: 0, ..whole };
      assert_eq!(Parts::peek(address(&nowhere)), None);
      assert_eq!(peek::<1>(8), None);
   }
}
