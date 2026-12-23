use std::{
   ffi::c_void,
   ptr,
   thread,
   time::{
      Duration,
      Instant,
   },
};

use super::SLOTS;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const OPEN_EXISTING: u32 = 3;
const INVALID_HANDLE: isize = -1;

#[link(name = "kernel32")]
unsafe extern "system" {
   fn CreateFileW(
      name: *const u16,
      access: u32,
      share: u32,
      security: *const c_void,
      disposition: u32,
      flags: u32,
      template: isize,
   ) -> isize;
   fn CloseHandle(handle: isize) -> i32;
   fn ReadFile(handle: isize, buf: *mut u8, len: u32, read: *mut u32, overlapped: *mut c_void) -> i32;
   fn WriteFile(
      handle: isize,
      buf: *const u8,
      len: u32,
      written: *mut u32,
      overlapped: *mut c_void,
   ) -> i32;
   fn PeekNamedPipe(
      handle: isize,
      buf: *mut u8,
      len: u32,
      read: *mut u32,
      available: *mut u32,
      left: *mut u32,
   ) -> i32;
   fn GetNamedPipeServerProcessId(handle: isize, pid: *mut u32) -> i32;
}

pub struct Pipe(isize);

impl Drop for Pipe {
   fn drop(&mut self) {
      unsafe { CloseHandle(self.0) };
   }
}

impl Pipe {
   pub fn ours() -> Option<Self> {
      let me = std::process::id();
      (0..SLOTS).find_map(|slot| {
         let name = format!(r"\\.\pipe\discord-ipc-{slot}")
            .encode_utf16()
            .chain(Some(0))
            .collect::<Vec<_>>();
         let handle = unsafe {
            CreateFileW(
               name.as_ptr(),
               GENERIC_READ | GENERIC_WRITE,
               0,
               ptr::null(),
               OPEN_EXISTING,
               0,
               0,
            )
         };
         if handle == INVALID_HANDLE || handle == 0 {
            return None;
         }
         let pipe = Self(handle);
         let mut server = 0;
         let known = unsafe { GetNamedPipeServerProcessId(handle, &raw mut server) } != 0;
         (known && server == me).then_some(pipe)
      })
   }

   pub fn write_all(&self, bytes: &[u8]) -> bool {
      let mut at = 0;
      while at < bytes.len() {
         let rest = &bytes[at..];
         let mut written = 0;
         let ok = unsafe {
            WriteFile(
               self.0,
               rest.as_ptr(),
               u32::try_from(rest.len()).unwrap_or(u32::MAX),
               &raw mut written,
               ptr::null_mut(),
            )
         };
         if ok == 0 || written == 0 {
            return false;
         }
         at += written as usize;
      }
      true
   }

   fn available(&self) -> Option<usize> {
      let mut available = 0;
      let ok = unsafe {
         PeekNamedPipe(
            self.0,
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            &raw mut available,
            ptr::null_mut(),
         )
      };
      (ok != 0).then_some(available as usize)
   }

   pub fn read_exact(&self, out: &mut [u8], deadline: Instant) -> bool {
      let mut at = 0;
      while at < out.len() {
         match self.available() {
            None => return false,
            Some(0) => {
               if Instant::now() >= deadline {
                  return false;
               }
               thread::sleep(Duration::from_millis(15));
               continue;
            },
            Some(_) => {},
         }
         let rest = &mut out[at..];
         let mut read = 0;
         let ok = unsafe {
            ReadFile(
               self.0,
               rest.as_mut_ptr(),
               u32::try_from(rest.len()).unwrap_or(u32::MAX),
               &raw mut read,
               ptr::null_mut(),
            )
         };
         if ok == 0 || read == 0 {
            return false;
         }
         at += read as usize;
      }
      true
   }

   pub fn waiting(&self) -> bool {
      self.available().is_some_and(|waiting| waiting > 0)
   }

   pub fn alive(&self) -> bool {
      self.available().is_some()
   }
}
