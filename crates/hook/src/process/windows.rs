use std::{
   borrow::Cow,
   ffi::{
      OsString,
      c_void,
   },
   io,
   mem::MaybeUninit,
   os::windows::ffi::OsStringExt,
   ptr,
   slice,
   sync::OnceLock,
};

use crate::{
   Error,
   image::{
      Format,
      FunctionTable,
      Image,
      Pdata,
      MappedPart,
   },
};

type Handle = *mut c_void;

const PAGE: usize = 0x1000;
const LONGEST_PATH: usize = 0x8000;
const RESERVE_AND_COMMIT: u32 = 0x3000;
const RELEASE: u32 = 0x8000;
const READ_WRITE_RUN: u32 = 0x40;

#[link(name = "kernel32")]
unsafe extern "system" {
   fn CloseHandle(handle: Handle) -> i32;
   fn GetCurrentProcess() -> Handle;
   fn GetCurrentThreadId() -> u32;
   fn GetModuleHandleA(name: *const u8) -> Handle;
   fn GetModuleHandleExW(flags: u32, inside: usize, module: *mut Handle) -> i32;
   fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
   fn GetThreadContext(thread: Handle, registers: *mut Registers) -> i32;
   fn GetThreadId(thread: Handle) -> u32;
   fn ResumeThread(thread: Handle) -> u32;
   fn SetThreadContext(thread: Handle, registers: *const Registers) -> i32;
   fn SuspendThread(thread: Handle) -> u32;
   fn GetModuleFileNameW(module: Handle, path: *mut u16, letters: u32) -> u32;
   fn K32EnumProcessModules(process: Handle, modules: *mut Handle, bytes: u32, needed: *mut u32) -> i32;
   fn ReadProcessMemory(process: Handle, from: usize, to: *mut u8, len: usize, read: *mut usize) -> i32;
   fn VirtualAlloc(at: usize, len: usize, kind: u32, protection: u32) -> *mut u8;
   fn VirtualFree(at: usize, len: usize, kind: u32) -> i32;
   fn VirtualProtect(at: usize, len: usize, protection: u32, before: *mut u32) -> i32;
   #[cfg(target_arch = "aarch64")]
   fn FlushInstructionCache(process: Handle, at: usize, len: usize) -> i32;
}

#[repr(C)]
struct FileHeader {
   signature:     [u8; 4],
   machine:       u16,
   sections:      u16,
   _symbols:      [u32; 3],
   optional_size: u16,
   _flags:        u16,
}

#[repr(C)]
struct Directory {
   rva: u32,
   len: u32,
}

#[repr(C)]
struct SectionHeader {
   _name: [u8; 8],
   size:  u32,
   rva:   u32,
   _file: [u32; 5],
   flags: u32,
}

unsafe fn peek<T>(addr: usize) -> T {
   unsafe { ptr::read_unaligned(addr as *const T) }
}

fn modules() -> Vec<Handle> {
   let mut modules: Vec<Handle> = Vec::with_capacity(512);
   loop {
      let room = modules.capacity() * size_of::<Handle>();
      let mut needed = 0;
      let listed = unsafe {
         K32EnumProcessModules(
            GetCurrentProcess(),
            modules.as_mut_ptr(),
            u32::try_from(room).unwrap_or(u32::MAX),
            &raw mut needed,
         )
      };
      let count = if listed == 0 { 0 } else { needed as usize / size_of::<Handle>() };
      if count <= modules.capacity() {
         unsafe { modules.set_len(count) };
         return modules;
      }
      modules.reserve(count + 32);
   }
}

impl Image<'static> {
   #[must_use]
   pub unsafe fn loaded() -> Vec<Self> {
      let mut path = vec![0; LONGEST_PATH];
      let named = |module: Handle| {
         let path = path_behind(module, &mut path);
         unsafe { load_headers(path, module.addr()) }
      };
      modules().into_iter().filter_map(named).collect()
   }
}

fn path_behind(module: Handle, path: &mut [u16]) -> String {
   let letters = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), LONGEST_PATH as u32) };
   OsString::from_wide(&path[..letters as usize]).to_string_lossy().into_owned()
}

pub fn image_at(addr: usize) -> Option<Image<'static>> {
   const INSIDE_AND_UNCOUNTED: u32 = 6;
   let mut module = ptr::null_mut();
   let found = unsafe { GetModuleHandleExW(INSIDE_AND_UNCOUNTED, addr, &raw mut module) } != 0;
   let path = found.then(|| path_behind(module, &mut vec![0; LONGEST_PATH]))?;
   unsafe { load_headers(path, module.addr()) }.filter(|image| image.is_made_of_code(addr))
}

unsafe fn load_headers(path: String, base: usize) -> Option<Image<'static>> {
   const NEW_HEADER_AT: usize = 0x3C;
   const WIDE: u16 = 0x20B;
   const EXCEPTIONS_AT: usize = 0x88;
   const RUN: u32 = 0x2000_0000;
   const READ: u32 = 0x4000_0000;
   const WRITE: u32 = 0x8000_0000;

   if base == 0 || unsafe { peek::<[u8; 2]>(base) } != *b"MZ" {
      return None;
   }
   let at = base + unsafe { peek::<u32>(base + NEW_HEADER_AT) } as usize;
   let header: FileHeader = unsafe { peek(at) };
   let optional = at + size_of::<FileHeader>();
   let sections = optional + usize::from(header.optional_size);
   if header.signature != *b"PE\0\0" || unsafe { peek::<u16>(optional) } != WIDE {
      return None;
   }

   let mut image = Image::new(path, Format::Pe);
   if sections - optional >= EXCEPTIONS_AT + size_of::<Directory>() {
      let table: Directory = unsafe { peek(optional + EXCEPTIONS_AT) };
      let pdata = Pdata::new(header.machine, base, base + table.rva as usize, table.len as usize);
      image.table = pdata.map_or(FunctionTable::Unlisted, FunctionTable::Pdata);
   }
   for index in 0..usize::from(header.sections) {
      let section: SectionHeader = unsafe { peek(sections + index * size_of::<SectionHeader>()) };
      if section.size == 0 || section.flags & READ == 0 {
         continue;
      }
      let addr = base + section.rva as usize;
      let bytes = unsafe { slice::from_raw_parts(addr as *const u8, section.size as usize) };
      image.segments.push(MappedPart {
         addr,
         bytes: Cow::Borrowed(bytes),
         holds_code: section.flags & RUN != 0,
         writable: section.flags & WRITE != 0,
      });
   }
   Some(image)
}

pub const fn page_size() -> usize {
   PAGE
}

fn protect(page: usize, protection: u32) -> io::Result<u32> {
   let mut before = 0;
   let changed = unsafe { VirtualProtect(page, PAGE, protection, &raw mut before) } != 0;
   changed.then_some(before).ok_or_else(io::Error::last_os_error)
}

pub struct Writable(Vec<(usize, u32)>);

impl Writable {
   pub fn open(pages: &[usize], _: usize) -> Result<Self, Error> {
      let mut open = Self(Vec::with_capacity(pages.len()));
      for &page in pages {
         let before = protect(page, READ_WRITE_RUN).map_err(|source| Error::Protect { addr: page, source })?;
         open.0.push((page, before));
      }
      Ok(open)
   }

   pub fn with_others_still(&self, steps: &[(usize, usize)], write: impl FnOnce()) -> io::Result<()> {
      let others = Others::hold()?;
      write();
      others.move_on(steps);
      Ok(())
   }
}

#[cfg(target_arch = "x86_64")]
mod registers {
   pub const SIZE: usize = 1232;
   pub const WANTED_AT: usize = 0x30;
   pub const NEXT_AT: usize = 0xF8;
   pub const CONTROL: u32 = 0x10_0001;
}

#[cfg(target_arch = "aarch64")]
mod registers {
   pub const SIZE: usize = 912;
   pub const WANTED_AT: usize = 0;
   pub const NEXT_AT: usize = 0x108;
   pub const CONTROL: u32 = 0x40_0001;
}

#[repr(C, align(16))]
struct Registers([u8; registers::SIZE]);

impl Registers {
   fn of(thread: Handle) -> Option<Self> {
      let mut all = Self([0; registers::SIZE]);
      all.0[registers::WANTED_AT..][..4].copy_from_slice(&registers::CONTROL.to_le_bytes());
      (unsafe { GetThreadContext(thread, &raw mut all) } != 0).then_some(all)
   }

   fn next(&self) -> usize {
      self.0[registers::NEXT_AT..].first_chunk().map_or(0, |next| usize::from_le_bytes(*next))
   }

   fn go_on_at(&mut self, addr: usize) {
      self.0[registers::NEXT_AT..][..size_of::<usize>()].copy_from_slice(&addr.to_le_bytes());
   }
}

type NextThread = unsafe extern "system" fn(Handle, Handle, u32, u32, u32, *mut Handle) -> i32;

fn next_thread() -> Option<NextThread> {
   static FOUND: OnceLock<Option<NextThread>> = OnceLock::new();
   *FOUND.get_or_init(|| {
      let library = unsafe { GetModuleHandleA(c"ntdll.dll".as_ptr().cast()) };
      let function = unsafe { GetProcAddress(library, c"NtGetNextThread".as_ptr().cast()) };
      (!function.is_null()).then(|| unsafe { std::mem::transmute::<*const c_void, NextThread>(function) })
   })
}

struct Others(Vec<(Handle, u32)>);

impl Others {
   fn hold() -> io::Result<Self> {
      const USUAL: usize = 256;

      let next = next_thread().ok_or_else(|| io::Error::other("Windows does not list the threads"))?;
      let mut room = USUAL;
      loop {
         let mut others = Self(Vec::with_capacity(room));
         while others.hold_new(next) {}
         if others.0.len() < room {
            return Ok(others);
         }
         drop(others);
         room *= 2;
      }
   }

   fn hold_new(&mut self, next: NextThread) -> bool {
      const HOLD_AND_MOVE: u32 = 0x81A;

      let before = self.0.len();
      let own = unsafe { GetCurrentThreadId() };
      let (mut thread, mut kept) = (ptr::null_mut(), true);
      while self.0.len() < self.0.capacity() {
         let mut following = ptr::null_mut();
         let status =
            unsafe { next(GetCurrentProcess(), thread, HOLD_AND_MOVE, 0, 0, &raw mut following) };
         if !kept {
            unsafe { CloseHandle(thread) };
         }
         kept = true;
         if status != 0 {
            break;
         }
         thread = following;
         let id = unsafe { GetThreadId(thread) };
         let known = id == own || self.0.iter().any(|(_, held)| *held == id);
         kept = !known && unsafe { SuspendThread(thread) } != u32::MAX;
         if kept {
            self.0.push((thread, id));
         }
      }
      if !kept {
         unsafe { CloseHandle(thread) };
      }
      self.0.len() > before
   }

   fn move_on(&self, steps: &[(usize, usize)]) {
      for (thread, _) in &self.0 {
         let Some(mut registers) = Registers::of(*thread) else {
            continue;
         };
         let next = registers.next();
         if let Some((_, to)) = steps.iter().find(|(from, _)| *from == next) {
            registers.go_on_at(*to);
            unsafe { SetThreadContext(*thread, &raw const registers) };
         }
      }
   }
}

impl Drop for Others {
   fn drop(&mut self) {
      for (thread, _) in &self.0 {
         unsafe {
            ResumeThread(*thread);
            CloseHandle(*thread);
         }
      }
   }
}

impl Drop for Writable {
   fn drop(&mut self) {
      for &(page, before) in &self.0 {
         drop(protect(page, before));
      }
   }
}

pub fn runnable(near: Option<usize>, len: usize) -> Option<usize> {
   let block = unsafe { VirtualAlloc(near.unwrap_or(0), len, RESERVE_AND_COMMIT, READ_WRITE_RUN) };
   (!block.is_null()).then(|| block.addr())
}

#[cfg(x86_desktop)]
pub fn return_it(block: usize, _: usize) {
   unsafe { VirtualFree(block, 0, RELEASE) };
}

pub unsafe fn write_new_code(at: usize, code: &[u8]) {
   unsafe { ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len()) };
   code_changed(at, code.len());
}

#[cfg(target_arch = "aarch64")]
pub fn code_changed(at: usize, len: usize) {
   unsafe { FlushInstructionCache(GetCurrentProcess(), at, len) };
}

#[cfg(target_arch = "x86_64")]
pub const fn code_changed(_: usize, _: usize) {}

#[must_use]
pub fn copy_from_process(addr: usize, len: usize) -> Option<Vec<u8>> {
   let mut bytes = Vec::with_capacity(len);
   let mut read = MaybeUninit::zeroed();
   let whole = unsafe { ReadProcessMemory(GetCurrentProcess(), addr, bytes.as_mut_ptr(), len, read.as_mut_ptr()) };
   let read = unsafe { read.assume_init() };
   unsafe { bytes.set_len(read) };
   (whole != 0 || read > 0).then_some(bytes)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn every_page_gets_its_own_protection_back() {
      const RIGHTS: [u32; 2] = [0x02, 0x20];
      let block = unsafe { VirtualAlloc(0, 2 * PAGE, RESERVE_AND_COMMIT, RIGHTS[0]) }.addr();
      assert_ne!(block, 0);
      let pages = [block, block + PAGE];
      protect(pages[1], RIGHTS[1]).unwrap();

      let open = Writable::open(&pages, PAGE).unwrap();
      pages.iter().for_each(|page| unsafe { (*page as *mut u8).write(0xC3) });
      drop(open);
      assert_eq!(pages.map(|page| protect(page, RIGHTS[0]).unwrap()), RIGHTS);
      assert_ne!(unsafe { VirtualFree(block, 0, RELEASE) }, 0);

      assert!(matches!(Writable::open(&[PAGE], PAGE), Err(Error::Protect { addr: PAGE, .. })));
   }
}
