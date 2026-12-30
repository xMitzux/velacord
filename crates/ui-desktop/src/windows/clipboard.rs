use std::ptr;

use windows_sys::Win32::{
   Foundation::{
      GlobalFree,
      HGLOBAL,
   },
   System::{
      DataExchange::{
         CloseClipboard,
         EmptyClipboard,
         GetClipboardData,
         OpenClipboard,
         SetClipboardData,
      },
      Memory::{
         GMEM_MOVEABLE,
         GlobalAlloc,
         GlobalLock,
         GlobalSize,
         GlobalUnlock,
      },
      Ole::CF_UNICODETEXT,
   },
};

use super::{
   wide,
   windows_error,
};
use crate::Error;

const TEXT: u32 = CF_UNICODETEXT as u32;
const LONGEST: usize = 1 << 20;

struct Clipboard;

impl Clipboard {
   fn open() -> Result<Self, Error> {
      if unsafe { OpenClipboard(ptr::null_mut()) } == 0 {
         return Err(windows_error("OpenClipboard"));
      }
      Ok(Self)
   }
}

impl Drop for Clipboard {
   fn drop(&mut self) {
      unsafe { CloseClipboard() };
   }
}

struct Memory(HGLOBAL);

impl Memory {
   fn filled(units: &[u16]) -> Result<Self, Error> {
      let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, size_of_val(units)) };
      if memory.is_null() {
         return Err(windows_error("GlobalAlloc"));
      }
      let memory = Self(memory);
      unsafe {
         let place = GlobalLock(memory.0).cast::<u16>();
         if place.is_null() {
            return Err(windows_error("GlobalLock"));
         }
         place.copy_from_nonoverlapping(units.as_ptr(), units.len());
         GlobalUnlock(memory.0);
      }
      Ok(memory)
   }

   fn give_to(self, _clipboard: &Clipboard) -> Result<(), Error> {
      if unsafe { SetClipboardData(TEXT, self.0) }.is_null() {
         return Err(windows_error("SetClipboardData"));
      }
      std::mem::forget(self);
      Ok(())
   }
}

impl Drop for Memory {
   fn drop(&mut self) {
      unsafe { GlobalFree(self.0) };
   }
}

pub fn copy(text: &str) -> Result<(), Error> {
   let memory = Memory::filled(&wide(text))?;
   let clipboard = Clipboard::open()?;
   if unsafe { EmptyClipboard() } == 0 {
      return Err(windows_error("EmptyClipboard"));
   }
   memory.give_to(&clipboard)
}

pub fn read() -> Option<String> {
   let _clipboard = Clipboard::open().ok()?;
   unsafe {
      let memory = GetClipboardData(TEXT);
      if memory.is_null() {
         return None;
      }
      let place = GlobalLock(memory).cast::<u16>();
      if place.is_null() {
         return None;
      }
      let longest = (GlobalSize(memory) / size_of::<u16>()).min(LONGEST);
      let units = std::slice::from_raw_parts(place, longest);
      let text = units
         .split(|&unit| unit == 0)
         .next()
         .map(String::from_utf16);
      GlobalUnlock(memory);
      text?.ok()
   }
}
