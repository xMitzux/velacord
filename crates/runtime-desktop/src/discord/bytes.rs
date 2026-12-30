use std::{
   ptr,
   sync::{
      Arc,
      atomic::{
         AtomicPtr,
         Ordering,
      },
   },
};

use super::memory::{
   self,
   VecParts,
};

type Owner = AtomicPtr<()>;

#[repr(C)]
struct Table {
   share:     unsafe extern "C" fn(&Owner, *const u8, usize) -> Bytes,
   to_vec:    unsafe extern "C" fn(*mut (), *const u8, usize) -> VecParts,
   to_mut:    unsafe extern "C" fn(*mut (), *const u8, usize) -> Growing,
   is_unique: unsafe extern "C" fn(&Owner) -> bool,
   release:   unsafe extern "C" fn(*mut (), *const u8, usize),
}

#[repr(C)]
pub struct Bytes {
   table: *const Table,
   start: *const u8,
   len:   usize,
   owner: Owner,
}

#[repr(C)]
struct Growing {
   start:  *mut u8,
   len:    usize,
   cap:    usize,
   origin: usize,
}

static OURS: Table = Table {
   share,
   to_vec,
   to_mut,
   is_unique,
   release,
};

impl Bytes {
   pub fn new(content: Vec<u8>) -> Self {
      let content = Arc::new(content);
      let (start, len) = (content.as_ptr(), content.len());
      Self::ours(start, len, Arc::into_raw(content).cast_mut().cast())
   }

   const fn ours(start: *const u8, len: usize, owner: *mut ()) -> Self {
      Self {
         table: &raw const OURS,
         start,
         len,
         owner: AtomicPtr::new(owner),
      }
   }

   pub const fn number(number: usize) -> Self {
      Self {
         table: ptr::null(),
         start: ptr::without_provenance(number),
         len:   0,
         owner: AtomicPtr::new(ptr::null_mut()),
      }
   }

   pub fn as_number(&self) -> Option<usize> {
      self.table.is_null().then(|| self.start.addr())
   }

   pub const unsafe fn read<'a>(&self) -> &'a [u8] {
      unsafe { memory::read(self.start, self.len) }
   }

   pub unsafe fn release(&self) {
      if let Some(table) = unsafe { self.table.as_ref() } {
         unsafe { (table.release)(self.owner.load(Ordering::Relaxed), self.start, self.len) };
      }
   }
}

unsafe extern "C" fn share(owner: &Owner, start: *const u8, len: usize) -> Bytes {
   let owner = owner.load(Ordering::Relaxed);
   if !owner.is_null() {
      unsafe { Arc::increment_strong_count(owner.cast::<Vec<u8>>()) };
   }
   Bytes::ours(start, len, owner)
}

unsafe extern "C" fn to_vec(owner: *mut (), start: *const u8, len: usize) -> VecParts {
   unsafe {
      let copy = VecParts::copy(memory::read(start, len));
      release(owner, start, len);
      copy.unwrap_or(VecParts::empty())
   }
}

unsafe extern "C" fn to_mut(owner: *mut (), start: *const u8, len: usize) -> Growing {
   let VecParts { cap, ptr, len } = unsafe { to_vec(owner, start, len) };
   Growing {
      start: ptr,
      len,
      cap,
      origin: origin(cap),
   }
}

const fn origin(cap: usize) -> usize {
   const FROM_VEC: usize = 1;
   const LARGEST: usize = 7;
   let class = (cap >> 10).bit_width() as usize;
   let class = if class > LARGEST { LARGEST } else { class };
   class << 2 | FROM_VEC
}

const unsafe extern "C" fn is_unique(_: &Owner) -> bool {
   false
}

unsafe extern "C" fn release(owner: *mut (), _: *const u8, _: usize) {
   if !owner.is_null() {
      unsafe { Arc::decrement_strong_count(owner.cast::<Vec<u8>>()) };
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_last_share_frees_the_content() {
      let whole = Bytes::new(vec![3, 1, 4]);
      let owner = whole.owner.load(Ordering::Relaxed).cast::<Vec<u8>>();
      unsafe {
         Arc::increment_strong_count(owner);
         let watch = Arc::from_raw(owner);
         let Table {
            share, is_unique, ..
         } = &*whole.table;
         let parts =
            [(0, 2), (1, 2)].map(|(at, len)| share(&whole.owner, whole.start.add(at), len));
         assert!(!is_unique(&whole.owner));
         whole.release();
         assert_eq!(parts.each_ref().map(|part| part.read()), [[3, 1], [1, 4]]);
         assert_eq!(Arc::strong_count(&watch), 3);
         parts.iter().for_each(|part| part.release());
         assert_eq!(Arc::strong_count(&watch), 1);
      }
   }

   #[test]
   fn a_number_is_not_read_as_bytes() {
      let number = Bytes::number(29);
      assert_eq!(number.as_number(), Some(29));
      assert_eq!(unsafe { number.read() }, b"");
      unsafe { number.release() };
      let text = Bytes::new(vec![1]);
      assert_eq!(text.as_number(), None);
      unsafe { text.release() };
   }

   #[test]
   fn the_origin_tells_the_first_size() {
      for (cap, class) in [
         (0, 0),
         (1023, 0),
         (1024, 1),
         (4096, 3),
         (1 << 16, 7),
         (1 << 30, 7),
      ] {
         assert_eq!(origin(cap), class << 2 | 1, "{cap}");
      }
   }
}
