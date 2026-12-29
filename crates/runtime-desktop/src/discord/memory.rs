use std::{
   ffi::c_void,
   ptr,
   slice,
};

use super::host_allocator;
use crate::{
   detour::function_at,
   gpui,
};

pub fn block(bytes: usize, align: usize) -> Option<*mut u8> {
   let block = match host_allocator() {
      (Some(alloc), _) => unsafe { alloc(bytes, align) },
      (None, _) => gpui::host_alloc(bytes, align)?,
   };
   (!block.is_null()).then_some(block)
}

pub unsafe fn free(block: *mut u8, bytes: usize, align: usize) {
   if bytes > 0
      && !block.is_null()
      && let (_, Some(dealloc)) = host_allocator()
   {
      unsafe { dealloc(block, bytes, align) };
   }
}

#[repr(C)]
pub struct VecParts {
   pub cap: usize,
   pub ptr: *mut u8,
   pub len: usize,
}

impl VecParts {
   pub const fn empty() -> Self {
      Self {
         cap: 0,
         ptr: ptr::dangling_mut(),
         len: 0,
      }
   }

   pub fn copy(bytes: &[u8]) -> Option<Self> {
      if bytes.is_empty() {
         return Some(Self::empty());
      }
      let ptr = block(bytes.len(), 1)?;
      unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
      Some(Self {
         cap: bytes.len(),
         ptr,
         len: bytes.len(),
      })
   }

   pub const unsafe fn read<'a>(&self) -> &'a [u8] {
      unsafe { read(self.ptr, self.len) }
   }

   pub unsafe fn set(&mut self, bytes: &[u8]) -> bool {
      if bytes.len() <= self.cap && !self.ptr.is_null() {
         unsafe { ptr::copy(bytes.as_ptr(), self.ptr, bytes.len()) };
         self.len = bytes.len();
         return true;
      }
      if host_allocator().1.is_none() {
         return false;
      }
      let Some(fresh) = Self::copy(bytes) else {
         return false;
      };
      unsafe { free(self.ptr, self.cap, 1) };
      *self = fresh;
      true
   }
}

pub const unsafe fn read<'a>(start: *const u8, len: usize) -> &'a [u8] {
   if len == 0 || start.is_null() {
      return &[];
   }
   unsafe { slice::from_raw_parts(start, len) }
}

#[derive(Default)]
pub struct Blocks(Vec<(*mut u8, usize, usize)>);

impl Blocks {
   pub fn take(&mut self, bytes: usize, align: usize) -> Result<*mut u8, String> {
      let block = block(bytes, align).ok_or("Discord's allocator gave nothing")?;
      self.0.push((block, bytes, align));
      Ok(block)
   }

   pub fn copy(&mut self, bytes: &[u8]) -> Result<*mut u8, String> {
      if bytes.is_empty() {
         return Ok(ptr::dangling_mut());
      }
      let block = self.take(bytes.len(), 1)?;
      unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), block, bytes.len()) };
      Ok(block)
   }

   pub fn shared_text(&mut self, text: &str) -> Result<*mut u8, String> {
      const COUNTS: usize = 2 * size_of::<usize>();
      let align = align_of::<usize>();
      let block = self.take((COUNTS + text.len()).next_multiple_of(align), align)?;
      unsafe {
         block.cast::<[usize; 2]>().write_unaligned([1, 1]);
         ptr::copy_nonoverlapping(text.as_ptr(), block.add(COUNTS), text.len());
      }
      Ok(block)
   }

   pub fn hand_over(mut self) {
      self.0.clear();
   }
}

impl Drop for Blocks {
   fn drop(&mut self) {
      for &(block, bytes, align) in &self.0 {
         unsafe { free(block, bytes, align) };
      }
   }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Object {
   pub data:  *mut c_void,
   pub table: *const c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ObjectTable {
   drop:      usize,
   pub size:  usize,
   pub align: usize,
}

impl ObjectTable {
   pub const unsafe fn at(table: *const c_void) -> Self {
      unsafe { table.cast::<Self>().read() }
   }

   pub unsafe fn end(self, data: *mut c_void) {
      if self.drop != 0 {
         let drop = function_at::<unsafe fn(*mut c_void)>(self.drop);
         unsafe { drop(data) };
      }
   }
}

pub struct Boxed(pub Object);

impl Drop for Boxed {
   fn drop(&mut self) {
      let Object { data, table } = self.0;
      if data.is_null() || table.is_null() {
         return;
      }
      unsafe {
         let table = ObjectTable::at(table);
         table.end(data);
         free(data.cast(), table.size, table.align);
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_text_is_changed_where_it_lies_if_it_fits() {
      let mut held = b"https://discord.com".to_vec();
      let mut raw = VecParts {
         cap: held.len(),
         ptr: held.as_mut_ptr(),
         len: held.len(),
      };
      let place = raw.ptr;
      unsafe {
         assert!(raw.set(b"http://127.0.0.1"));
         assert_eq!(raw.read(), b"http://127.0.0.1");
         assert_eq!((raw.ptr, raw.cap), (place, held.len()));
         assert!(!raw.set(b"a text that does not fit in there"));
         assert_eq!(raw.read(), b"http://127.0.0.1");
         assert!(raw.set(b""));
         assert_eq!(raw.read(), b"");
         assert!(raw.set(b"https://example.com"));
         assert_eq!((raw.ptr, raw.read()), (place, &b"https://example.com"[..]));
      }
   }

   #[test]
   fn nothing_is_read_from_nowhere() {
      assert_eq!(unsafe { read(ptr::null(), 5) }, b"");
      assert_eq!(unsafe { VecParts::empty().read() }, b"");
   }
}
