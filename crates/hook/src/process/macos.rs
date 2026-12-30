use std::{
   borrow::Cow,
   ffi::{
      CStr,
      c_char,
      c_void,
   },
   io,
   ptr,
   slice,
};

use libc::c_int;

use crate::{
   Error,
   image::{
      BuildId,
      Format,
      FunctionStarts,
      FunctionTable,
      Image,
      MappedPart,
   },
};

type Port = u32;

unsafe extern "C" {
   static mach_task_self_: Port;

   fn _dyld_image_count() -> u32;
   fn _dyld_get_image_header(index: u32) -> *const MachHeader;
   fn _dyld_get_image_name(index: u32) -> *const c_char;

   fn mach_thread_self() -> Port;
   fn mach_port_deallocate(task: Port, name: Port) -> c_int;
   fn task_threads(task: Port, threads: *mut *mut Port, count: *mut u32) -> c_int;
   fn thread_get_state(thread: Port, kind: c_int, state: *mut usize, count: *mut u32) -> c_int;
   fn thread_set_state(thread: Port, kind: c_int, state: *const usize, count: u32) -> c_int;
   fn thread_suspend(thread: Port) -> c_int;
   fn thread_resume(thread: Port) -> c_int;
   fn vm_deallocate(task: Port, addr: usize, len: usize) -> c_int;
   fn vm_protect(task: Port, addr: usize, len: usize, maximum: u32, allowed: c_int) -> c_int;
   fn vm_region_64(
      task: Port,
      addr: *mut usize,
      len: *mut usize,
      kind: c_int,
      info: *mut c_int,
      info_len: *mut u32,
      object: *mut Port,
   ) -> c_int;
   fn mach_vm_read_overwrite(task: Port, from: u64, len: u64, to: u64, read: *mut u64) -> c_int;
   fn sys_icache_invalidate(at: usize, len: usize);
   #[cfg(target_arch = "aarch64")]
   fn pthread_jit_write_protect_np(on: c_int);
}

#[repr(C)]
struct MachHeader {
   magic:     u32,
   _kind:     [u32; 3],
   commands:  u32,
   _size:     u32,
   _flags:    u32,
   _reserved: u32,
}

#[repr(C)]
struct Command {
   kind: u32,
   size: u32,
}

#[repr(C)]
struct SegmentCommand {
   _command: Command,
   name:     [u8; 16],
   addr:     usize,
   size:     usize,
   file_at:  usize,
   _in_file: usize,
   _maximum: c_int,
   allowed:  c_int,
   sections: u32,
   _flags:   u32,
}

#[repr(C)]
struct Section {
   _names:   [u8; 32],
   addr:     usize,
   size:     usize,
   _file:    [u32; 4],
   flags:    u32,
   _more:    [u32; 3],
}

#[repr(C)]
struct LinkeditData {
   _command: Command,
   file_at:  u32,
   size:     u32,
}

fn label_for(segment: &SegmentCommand) -> &[u8] {
   segment.name.split(|letter| *letter == 0).next().unwrap_or_default()
}

impl Image<'static> {
   #[must_use]
   pub unsafe fn loaded() -> Vec<Self> {
      let count = unsafe { _dyld_image_count() };
      let image = |index| unsafe { load_headers(_dyld_get_image_header(index), _dyld_get_image_name(index)) };
      (0..count).filter_map(image).collect()
   }
}

unsafe fn load_headers(header: *const MachHeader, name: *const c_char) -> Option<Image<'static>> {
   const MAGIC: u32 = 0xFEED_FACF;
   const SEGMENT: u32 = 0x19;
   const UUID: u32 = 0x1B;
   const FUNCTION_STARTS: u32 = 0x26;

   if header.is_null() || unsafe { (*header).magic } != MAGIC {
      return None;
   }
   let path = if name.is_null() { Cow::default() } else { unsafe { CStr::from_ptr(name) }.to_string_lossy() };
   let mut image = Image::new(path, Format::MachO);
   let (mut segments, mut starts) = (Vec::new(), None);
   let mut at = unsafe { header.add(1) }.addr();
   for _ in 0..unsafe { (*header).commands } {
      let command = at as *const Command;
      match unsafe { (*command).kind } {
         SEGMENT => segments.push(unsafe { &*(at as *const SegmentCommand) }),
         FUNCTION_STARTS => starts = Some(unsafe { &*(at as *const LinkeditData) }),
         UUID if image.build_id.is_none() => {
            let id = (at + size_of::<Command>()) as *const [u8; 16];
            image.build_id = BuildId::from_bytes(unsafe { &*id });
         },
         _ => {},
      }
      at += unsafe { (*command).size } as usize;
   }

   let named = |name: &[u8]| segments.iter().find(|segment| label_for(segment) == name);
   let text = named(b"__TEXT");
   let slide = text.map_or(0, |text| header.addr().wrapping_sub(text.addr));
   if let Some(starts) = starts
      && let Some(links) = named(b"__LINKEDIT")
      && let Some(into) = (starts.file_at as usize).checked_sub(links.file_at)
      && text.is_some()
      && starts.size > 0
   {
      let list = (links.addr + into).wrapping_add(slide);
      image.table = FunctionTable::Starts(FunctionStarts::new(list, starts.size as usize, header.addr()));
   }
   for segment in segments {
      unsafe { map(segment, slide, &mut image.segments) };
   }
   Some(image)
}

unsafe fn map(segment: &SegmentCommand, slide: usize, mapped: &mut Vec<MappedPart<'static>>) {
   const HOLDS_CODE: u32 = 0x8000_0400;
   const LOCKED_AFTER_START: [&[u8]; 2] = [b"__DATA_CONST", b"__AUTH_CONST"];

   let allows = |flag: c_int| segment.allowed & flag != 0;
   let mut add = |addr: usize, size: usize, holds_code: bool, writable: bool| {
      let addr = addr.wrapping_add(slide);
      let bytes = Cow::Borrowed(unsafe { slice::from_raw_parts(addr as *const u8, size) });
      mapped.push(MappedPart { addr, bytes, holds_code, writable });
   };
   if segment.size == 0 || !allows(libc::PROT_READ) {
      return;
   }
   if allows(libc::PROT_EXEC) {
      let first = unsafe { ptr::from_ref(segment).add(1) }.cast::<Section>();
      for section in unsafe { slice::from_raw_parts(first, segment.sections as usize) } {
         add(section.addr, section.size, section.flags & HOLDS_CODE != 0, false);
      }
      return;
   }
   let locked = LOCKED_AFTER_START.contains(&label_for(segment));
   add(segment.addr, segment.size, false, allows(libc::PROT_WRITE) && !locked);
}

struct OthersPaused {
   threads: *mut Port,
   count:   u32,
   own:     Port,
}

impl OthersPaused {
   fn pause() -> Result<Self, c_int> {
      let mut others = Self { threads: ptr::null_mut(), count: 0, own: unsafe { mach_thread_self() } };
      let status = unsafe { task_threads(mach_task_self_, &raw mut others.threads, &raw mut others.count) };
      if status != 0 {
         others.count = 0;
         return Err(status);
      }
      for thread in others.others() {
         unsafe { thread_suspend(thread) };
      }
      Ok(others)
   }

   fn all(&self) -> impl Iterator<Item = Port> + use<> {
      let threads = self.threads;
      (0..self.count as usize).map(move |at| unsafe { threads.add(at).read() })
   }

   fn others(&self) -> impl Iterator<Item = Port> + use<> {
      let own = self.own;
      self.all().filter(move |thread| *thread != own)
   }
}

#[cfg(target_arch = "x86_64")]
mod registers {
   pub const KIND: i32 = 4;
   pub const COUNT: usize = 42;
   pub const NEXT_AT: usize = 16;
}

#[cfg(target_arch = "aarch64")]
mod registers {
   pub const KIND: i32 = 6;
   pub const COUNT: usize = 68;
   pub const NEXT_AT: usize = 32;
}

impl OthersPaused {
   fn move_on(&self, steps: &[(usize, usize)]) {
      for thread in self.others() {
         let mut all = [0_usize; registers::COUNT / 2];
         let mut count = registers::COUNT as u32;
         let known = unsafe { thread_get_state(thread, registers::KIND, all.as_mut_ptr(), &raw mut count) };
         let next = all[registers::NEXT_AT];
         if known == 0
            && let Some((_, to)) = steps.iter().find(|(from, _)| *from == next)
         {
            all[registers::NEXT_AT] = *to;
            unsafe { thread_set_state(thread, registers::KIND, all.as_ptr(), count) };
         }
      }
   }
}

impl Drop for OthersPaused {
   fn drop(&mut self) {
      for thread in self.others() {
         unsafe { thread_resume(thread) };
      }
      let len = self.count as usize * size_of::<Port>();
      unsafe {
         for thread in self.all() {
            mach_port_deallocate(mach_task_self_, thread);
         }
         mach_port_deallocate(mach_task_self_, self.own);
         vm_deallocate(mach_task_self_, self.threads.addr(), len);
      }
   }
}

pub struct Writable {
   paused: Option<OthersPaused>,
   pages:  Vec<(usize, c_int)>,
   open:   usize,
   size:   usize,
}

enum Refusal {
   Errno(c_int),
   Mach(&'static str, c_int),
}

impl Refusal {
   fn at(self, addr: usize) -> Error {
      let source = match self {
         Self::Errno(errno) => io::Error::from_raw_os_error(errno),
         Self::Mach(call, status) => io::Error::other(format!("{call} returned {status}")),
      };
      Error::Protect { addr, source }
   }
}

impl Writable {
   pub fn open(pages: &[usize], size: usize) -> Result<Self, Error> {
      let mut known = Vec::with_capacity(pages.len());
      for &page in pages {
         known.push((page, allowed_at(page).ok_or(Error::Unmapped { addr: page })?));
      }
      let code = known.iter().any(|(_, allowed)| allowed & libc::PROT_EXEC != 0);
      let mut writable = Self { paused: None, pages: known, open: 0, size };
      if code {
         match OthersPaused::pause() {
            Ok(paused) => writable.paused = Some(paused),
            Err(status) => return Err(Refusal::Mach("task_threads", status).at(pages[0])),
         }
      }
      while let Some(&(page, allowed)) = writable.pages.get(writable.open) {
         if let Err(refusal) = writable.protect(page, allowed, true) {
            drop(writable);
            return Err(refusal.at(page));
         }
         writable.open += 1;
      }
      Ok(writable)
   }

   pub fn with_others_still(&self, steps: &[(usize, usize)], write: impl FnOnce()) -> io::Result<()> {
      let status = |status| io::Error::other(format!("task_threads returned {status}"));
      let held = if self.paused.is_none() { Some(OthersPaused::pause().map_err(status)?) } else { None };
      write();
      if let Some(paused) = held.as_ref().or(self.paused.as_ref()) {
         paused.move_on(steps);
      }
      Ok(())
   }

   fn protect(&self, page: usize, allowed: c_int, write: bool) -> Result<(), Refusal> {
      const COPY: c_int = 0x10;

      if self.paused.is_none() {
         let allowed = if write { allowed | libc::PROT_WRITE } else { allowed };
         let changed = unsafe { libc::mprotect(page as *mut c_void, self.size, allowed) };
         return if changed == 0 { Ok(()) } else { Err(Refusal::Errno(unsafe { *libc::__error() })) };
      }
      let allowed = if write { libc::PROT_READ | libc::PROT_WRITE | COPY } else { allowed };
      let status = unsafe { vm_protect(mach_task_self_, page, self.size, 0, allowed) };
      if status == 0 { Ok(()) } else { Err(Refusal::Mach("vm_protect", status)) }
   }
}

impl Drop for Writable {
   fn drop(&mut self) {
      for &(page, allowed) in &self.pages[..self.open] {
         if self.paused.is_some() {
            code_changed(page, self.size);
         }
         _ = self.protect(page, allowed, false);
      }
      self.paused = None;
   }
}

fn allowed_at(addr: usize) -> Option<c_int> {
   const BASIC_INFO: c_int = 9;
   const INFO_LEN: usize = 9;

   let (mut start, mut len, mut object) = (addr, 0, 0);
   let mut info = [0; INFO_LEN];
   let mut info_len = INFO_LEN as u32;
   let answer = unsafe {
      let ourselves = mach_task_self_;
      vm_region_64(
         ourselves,
         &raw mut start,
         &raw mut len,
         BASIC_INFO,
         info.as_mut_ptr(),
         &raw mut info_len,
         &raw mut object,
      )
   };
   (answer == 0 && (start..start + len).contains(&addr)).then_some(info[0])
}

pub unsafe fn write_new_code(at: usize, code: &[u8]) {
   #[cfg(target_arch = "aarch64")]
   unsafe {
      pthread_jit_write_protect_np(0);
   }
   unsafe { ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len()) };
   #[cfg(target_arch = "aarch64")]
   unsafe {
      pthread_jit_write_protect_np(1);
   }
   code_changed(at, code.len());
}

pub fn code_changed(at: usize, len: usize) {
   unsafe { sys_icache_invalidate(at, len) };
}

#[must_use]
pub fn copy_from_process(addr: usize, len: usize) -> Option<Vec<u8>> {
   let mut bytes: Vec<u8> = Vec::with_capacity(len);
   let mut read = 0;
   let status = unsafe {
      mach_vm_read_overwrite(mach_task_self_, addr as u64, len as u64, bytes.as_mut_ptr() as u64, &raw mut read)
   };
   let read = usize::try_from(read).ok().filter(|read| status == 0 && *read > 0)?;
   unsafe { bytes.set_len(read) };
   Some(bytes)
}
