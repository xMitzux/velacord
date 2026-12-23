#[cfg(any(x86_desktop, arm64_desktop))]
use std::ptr::NonNull;
use std::{
   borrow::Cow,
   collections::HashMap,
   fmt,
   path::Path,
   sync::{
      LazyLock,
      PoisonError,
   },
};
#[cfg(unix)]
use std::{
   ffi::{
      CStr,
      c_int,
      c_void,
   },
   slice,
   sync::atomic::{
      AtomicUsize,
      Ordering,
   },
};
#[cfg(windows)]
use std::{
   ffi::{
      OsString,
      c_void,
   },
   os::windows::ffi::OsStringExt,
   slice,
   sync::atomic::{
      AtomicUsize,
      Ordering,
   },
};

use memchr::memmem;

use crate::pattern::Pattern;

#[cfg(any(unix, windows))]
static PROTECT: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(x86_desktop)]
pub(crate) const ABSOLUTE_JUMP_LEN: usize = crate::x86::ENTRY_JUMP_LEN;

#[cfg(x86_desktop)]
pub(crate) fn absolute_jump(to: usize) -> [u8; ABSOLUTE_JUMP_LEN] {
   let mut jump = [0; ABSOLUTE_JUMP_LEN];
   jump[..2].copy_from_slice(&[0xFF, 0x25]);
   jump[6..].copy_from_slice(&to.to_le_bytes());
   jump
}

#[cfg(windows)]
pub(crate) fn alloc_exec(at: usize, len: usize) -> Option<usize> {
   let page = unsafe {
      win32::VirtualAlloc(
         at as *const c_void,
         len,
         win32::MEM_COMMIT_RESERVE,
         win32::PAGE_EXECUTE_READWRITE,
      )
   };
   (!page.is_null()).then_some(page as usize)
}

#[cfg(all(any(target_os = "linux", target_os = "macos"), target_arch = "x86_64"))]
pub(crate) fn alloc_exec(at: usize, len: usize) -> Option<usize> {
   let page = unsafe {
      libc::mmap(
         at as *mut c_void,
         len,
         libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
         libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
         -1,
         0,
      )
   };
   (page != libc::MAP_FAILED).then_some(page as usize)
}

#[cfg(all(windows, target_arch = "x86_64"))]
const fn free_exec(_: usize, _: usize) {
}

#[cfg(all(any(target_os = "linux", target_os = "macos"), target_arch = "x86_64"))]
fn free_exec(addr: usize, len: usize) {
   unsafe { libc::munmap(addr as *mut c_void, len) };
}

const NT_GNU_BUILD_ID: u32 = 3;
#[cfg(all(unix, not(target_vendor = "apple")))]
const PF_X: u32 = 1;
#[cfg(all(unix, not(target_vendor = "apple")))]
const PF_W: u32 = 2;
#[cfg(all(unix, not(target_vendor = "apple")))]
const PF_R: u32 = 4;
#[cfg(all(unix, not(target_vendor = "apple")))]
const PT_ARM_EXIDX: u32 = 0x7000_0001;

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
   fn _dyld_image_count() -> u32;
   fn _dyld_get_image_header(index: u32) -> *const c_void;
   fn _dyld_get_image_name(index: u32) -> *const std::ffi::c_char;
   fn _dyld_get_image_slide(header: *const c_void) -> isize;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct BuildId {
   len:   u8,
   bytes: [u8; 32],
}

impl BuildId {
   #[must_use]
   pub fn from_bytes(id: &[u8]) -> Option<Self> {
      if id.is_empty() || id.len() > 32 {
         return None;
      }
      let mut bytes = [0; 32];
      bytes[..id.len()].copy_from_slice(id);
      Some(Self {
         len: u8::try_from(id.len()).ok()?,
         bytes,
      })
   }

   #[must_use]
   pub fn as_bytes(&self) -> &[u8] {
      &self.bytes[..usize::from(self.len)]
   }

   #[must_use]
   pub fn from_notes(mut notes: &[u8]) -> Option<Self> {
      let word = |bytes: &[u8], at: usize| -> Option<u32> {
         Some(u32::from_ne_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
      };
      let align4 = |len: u32| (len as usize).next_multiple_of(4);
      while notes.len() >= 12 {
         let (name_len, desc_len, kind) = (word(notes, 0)?, word(notes, 4)?, word(notes, 8)?);
         let name = notes.get(12..12 + name_len as usize)?;
         let desc_at = 12 + align4(name_len);
         let desc = notes.get(desc_at..desc_at + desc_len as usize)?;
         if kind == NT_GNU_BUILD_ID && name == b"GNU\0" {
            return Self::from_bytes(desc);
         }
         notes = notes.get(desc_at + align4(desc_len)..)?;
      }
      None
   }
}

impl fmt::Display for BuildId {
   fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
      self
         .as_bytes()
         .iter()
         .try_for_each(|byte| write!(formatter, "{byte:02x}"))
   }
}

impl fmt::Debug for BuildId {
   fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
      write!(formatter, "BuildId({self})")
   }
}

pub struct Segment<'a> {
   pub addr:       usize,
   pub bytes:      Cow<'a, [u8]>,
   pub executable: bool,
   pub writable:   bool,
}

impl Segment<'_> {
   #[must_use]
   pub fn contains(&self, addr: usize) -> bool {
      (self.addr..self.addr + self.bytes.len()).contains(&addr)
   }
}

pub struct Image<'a> {
   pub path:            String,
   pub format:          Format,
   pub build_id:        Option<BuildId>,
   pub segments:        Vec<Segment<'a>>,
   pub eh_frame_hdr:    Option<usize>,
   pub arm_exidx:       Option<(usize, usize)>,
   pub pdata:           Option<Pdata>,
   pub pointer_width:   usize,
   pub function_starts: Option<FunctionStarts>,
   pub data_hits:       DataHits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
   Elf,
   MachO,
   Pe,
}

static SEARCH_THREADS: LazyLock<usize> =
   LazyLock::new(|| std::thread::available_parallelism().map_or(1, |threads| threads.get().min(8)));

#[derive(Default)]
pub struct DataHits(std::sync::Mutex<HashMap<Box<[u8]>, Vec<usize>>>);

pub struct FunctionStarts {
   pub data: usize,
   pub len:  usize,
   pub text: usize,
   decoded:  std::sync::OnceLock<Vec<usize>>,
}

impl FunctionStarts {
   #[must_use]
   pub const fn new(data: usize, len: usize, text: usize) -> Self {
      Self {
         data,
         len,
         text,
         decoded: std::sync::OnceLock::new(),
      }
   }

   fn starts(&self, image: &Image<'_>) -> &[usize] {
      self.decoded.get_or_init(|| {
         let Some(bytes) = image.read(self.data, self.len) else {
            return Vec::new();
         };
         let mut starts = Vec::new();
         let (mut at, mut delta, mut shift) = (self.text, 0usize, 0u32);
         for &byte in bytes {
            delta |= usize::from(byte & 0x7F).checked_shl(shift).unwrap_or(0);
            shift += 7;
            if byte & 0x80 != 0 {
               continue;
            }
            if delta == 0 {
               break;
            }
            at = at.wrapping_add(delta);
            starts.push(at);
            (delta, shift) = (0, 0);
         }
         starts
      })
   }
}

#[cfg(target_vendor = "apple")]
impl Image<'static> {
   #[must_use]
   #[expect(
      clippy::too_many_lines,
      reason = "one walk over each image's load commands"
   )]
   pub unsafe fn loaded() -> Vec<Self> {
      const MH_MAGIC_64: u32 = 0xFEED_FACF;
      const LC_SEGMENT_64: u32 = 0x19;
      const LC_UUID: u32 = 0x1B;
      const LC_FUNCTION_STARTS: u32 = 0x26;
      const SEGMENT_COMMAND_SIZE: usize = 72;
      const SECTION_SIZE: usize = 80;
      const INSTRUCTIONS: u32 = 0x8000_0400;
      const READ_ONLY_AFTER_FIXUPS: [&[u8]; 2] = [b"__DATA_CONST", b"__AUTH_CONST"];

      let u32_at = |at: usize| unsafe { std::ptr::read_unaligned(at as *const u32) };
      let word_at = |at: usize| unsafe { std::ptr::read_unaligned(at as *const usize) };
      let name_at = |at: usize| {
         let name = unsafe { slice::from_raw_parts(at as *const u8, 16) };
         &name[..name.iter().position(|&byte| byte == 0).unwrap_or(16)]
      };

      let count = unsafe { _dyld_image_count() };
      (0..count)
         .filter_map(|index| {
            let header = unsafe { _dyld_get_image_header(index) };
            if header.is_null() || u32_at(header as usize) != MH_MAGIC_64 {
               return None;
            }
            let slide = unsafe { _dyld_get_image_slide(header) };
            let name = unsafe { _dyld_get_image_name(index) };
            let path = if name.is_null() {
               String::new()
            } else {
               unsafe { CStr::from_ptr(name) }
                  .to_string_lossy()
                  .into_owned()
            };
            let (mut build_id, mut segments) = (None, Vec::new());
            let (mut linkedit, mut text, mut starts) = (None, None, None);
            let mut push = |addr: usize, len: usize, executable: bool, writable: bool| {
               let addr = addr.wrapping_add_signed(slide);
               let bytes = unsafe { slice::from_raw_parts(addr as *const u8, len) };
               segments.push(Segment {
                  addr,
                  bytes: Cow::Borrowed(bytes),
                  executable,
                  writable,
               });
            };

            let base = header as usize;
            let mut command = base + 32;
            for _ in 0..u32_at(base + 16) {
               let kind = u32_at(command);
               if kind == LC_SEGMENT_64 {
                  let (vmaddr, vmsize) = (word_at(command + 24), word_at(command + 32));
                  match name_at(command + 8) {
                     b"__TEXT" => text = Some(vmaddr),
                     b"__LINKEDIT" => linkedit = Some((vmaddr, word_at(command + 40))),
                     _ => {},
                  }
                  let initprot = u32_at(command + 60).cast_signed();
                  let readable = vmsize != 0 && initprot & libc::PROT_READ != 0;
                  if readable && initprot & libc::PROT_EXEC != 0 {
                     for at in 0..u32_at(command + 64) as usize {
                        let section = command + SEGMENT_COMMAND_SIZE + at * SECTION_SIZE;
                        let flags = u32_at(section + 64);
                        let (addr, size) = (word_at(section + 32), word_at(section + 40));
                        push(addr, size, flags & INSTRUCTIONS != 0, false);
                     }
                  } else if readable {
                     let writable = initprot & libc::PROT_WRITE != 0
                        && !READ_ONLY_AFTER_FIXUPS.contains(&name_at(command + 8));
                     push(vmaddr, vmsize, false, writable);
                  }
               } else if kind == LC_FUNCTION_STARTS {
                  starts = Some((u32_at(command + 8) as usize, u32_at(command + 12) as usize));
               } else if kind == LC_UUID && build_id.is_none() {
                  let uuid = unsafe { slice::from_raw_parts((command + 8) as *const u8, 16) };
                  build_id = BuildId::from_bytes(uuid);
               }
               command += u32_at(command + 4) as usize;
            }
            let function_starts = match (starts, linkedit, text) {
               (Some((offset, len)), Some((vmaddr, fileoff)), Some(text)) if len > 0 => {
                  offset.checked_sub(fileoff).map(|into| {
                     FunctionStarts::new(
                        (vmaddr + into).wrapping_add_signed(slide),
                        len,
                        text.wrapping_add_signed(slide),
                     )
                  })
               },
               _ => None,
            };
            Some(Image {
               path,
               format: Format::MachO,
               build_id,
               segments,
               eh_frame_hdr: None,
               arm_exidx: None,
               pdata: None,
               pointer_width: size_of::<usize>(),
               function_starts,
               data_hits: DataHits::default(),
            })
         })
         .collect()
   }

   pub unsafe fn swap_words(&self, writes: &[(usize, usize)]) -> Result<Vec<usize>, crate::Error> {
      let page_size =
         usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(16384);
      let mut pages = writes
         .iter()
         .map(|&(slot, _)| slot & !(page_size - 1))
         .collect::<Vec<usize>>();
      pages.sort_unstable();
      pages.dedup();
      let restore = pages
         .iter()
         .map(|&page| {
            region_protection(page)
               .map(|prot| (page, prot))
               .ok_or(crate::Error::Unmapped { addr: page })
         })
         .collect::<Result<Vec<_>, _>>()?;
      if restore.iter().any(|&(_, prot)| prot & libc::PROT_EXEC != 0) {
         return unsafe { swap_code(writes, page_size, &restore) };
      }
      unsafe { swap_protected(writes, page_size, &restore) }
   }
}

#[cfg(target_vendor = "apple")]
pub unsafe fn swap_words(writes: &[(usize, usize)]) -> Result<Vec<usize>, crate::Error> {
   let page_size = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(16384);
   let mut pages = writes.iter().map(|&(slot, _)| slot & !(page_size - 1)).collect::<Vec<usize>>();
   pages.sort_unstable();
   pages.dedup();
   let restore = pages
      .iter()
      .map(|&page| {
         region_protection(page)
            .map(|prot| (page, prot))
            .ok_or(crate::Error::Unmapped { addr: page })
      })
      .collect::<Result<Vec<_>, _>>()?;
   if restore.iter().any(|&(_, prot)| prot & libc::PROT_EXEC != 0) {
      return unsafe { swap_code(writes, page_size, &restore) };
   }
   unsafe { swap_protected(writes, page_size, &restore) }
}

#[cfg(target_vendor = "apple")]
unsafe fn swap_code(
   writes: &[(usize, usize)],
   page_size: usize,
   restore: &[(usize, c_int)],
) -> Result<Vec<usize>, crate::Error> {
   const VM_PROT_READ: c_int = 1;
   const VM_PROT_WRITE: c_int = 2;
   const VM_PROT_COPY: c_int = 0x10;

   let protect =
      |page: usize, prot: c_int| unsafe { vm_protect(mach_task_self_, page, page_size, 0, prot) };

   let _serial = PROTECT
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
   let mut previous = Vec::with_capacity(writes.len());
   let failed = {
      let _others = Suspended::others(restore.first().map_or(0, |&(page, _)| page))?;
      let failed = restore.iter().enumerate().find_map(|(done, &(page, _))| {
         let status = protect(page, VM_PROT_READ | VM_PROT_WRITE | VM_PROT_COPY);
         (status != 0).then_some((done, page, status))
      });
      let writable = failed.map_or(restore.len(), |(done, ..)| done);
      if failed.is_none() {
         for &(slot, value) in writes {
            let slot = unsafe { AtomicUsize::from_ptr(slot as *mut usize) };
            previous.push(slot.swap(value, Ordering::AcqRel));
         }
      }
      for &(page, prot) in &restore[..writable] {
         unsafe { sys_icache_invalidate(page as *mut c_void, page_size) };
         protect(page, prot);
      }
      failed
   };
   match failed {
      None => Ok(previous),
      Some((_, page, status)) => {
         Err(crate::Error::Protect {
            addr:   page,
            source: std::io::Error::other(format!("vm_protect returned {status}")),
         })
      },
   }
}

#[cfg(target_vendor = "apple")]
struct Suspended {
   threads: *mut u32,
   count:   u32,
   this:    u32,
}

#[cfg(target_vendor = "apple")]
impl Suspended {
   fn others(page: usize) -> Result<Self, crate::Error> {
      let (mut threads, mut count) = (std::ptr::null_mut(), 0);
      let status = unsafe { task_threads(mach_task_self_, &raw mut threads, &raw mut count) };
      if status != 0 {
         return Err(crate::Error::Protect {
            addr:   page,
            source: std::io::Error::other(format!("task_threads returned {status}")),
         });
      }
      let this = unsafe { mach_thread_self() };
      let suspended = Self {
         threads,
         count,
         this,
      };
      for &thread in suspended.threads() {
         if thread != this {
            unsafe { thread_suspend(thread) };
         }
      }
      Ok(suspended)
   }

   const fn threads(&self) -> &[u32] {
      if self.threads.is_null() {
         return &[];
      }
      unsafe { std::slice::from_raw_parts(self.threads, self.count as usize) }
   }
}

#[cfg(target_vendor = "apple")]
impl Drop for Suspended {
   fn drop(&mut self) {
      for &thread in self.threads() {
         unsafe {
            if thread != self.this {
               thread_resume(thread);
            }
            mach_port_deallocate(mach_task_self_, thread);
         }
      }
      unsafe {
         vm_deallocate(
            mach_task_self_,
            self.threads as usize,
            self.count as usize * size_of::<u32>(),
         );
         mach_port_deallocate(mach_task_self_, self.this);
      }
   }
}

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
   static mach_task_self_: u32;
   fn vm_protect(
      task: u32,
      address: usize,
      size: usize,
      set_maximum: u32,
      protection: c_int,
   ) -> c_int;
   fn sys_icache_invalidate(start: *mut c_void, len: usize);
   fn task_threads(task: u32, threads: *mut *mut u32, count: *mut u32) -> c_int;
   fn mach_thread_self() -> u32;
   fn thread_suspend(thread: u32) -> c_int;
   fn thread_resume(thread: u32) -> c_int;
   fn mach_port_deallocate(task: u32, name: u32) -> c_int;
   fn vm_deallocate(task: u32, address: usize, size: usize) -> c_int;
   fn vm_region_64(
      task: u32,
      address: *mut usize,
      size: *mut usize,
      flavor: c_int,
      info: *mut c_int,
      count: *mut u32,
      object_name: *mut u32,
   ) -> c_int;
}

#[cfg(target_vendor = "apple")]
fn region_protection(addr: usize) -> Option<c_int> {
   const VM_REGION_BASIC_INFO_64: c_int = 9;
   const VM_REGION_BASIC_INFO_COUNT_64: u32 = 9;

   let (mut start, mut size, mut object) = (addr, 0usize, 0u32);
   let mut info = [0 as c_int; VM_REGION_BASIC_INFO_COUNT_64 as usize];
   let mut count = VM_REGION_BASIC_INFO_COUNT_64;
   let status = unsafe {
      vm_region_64(
         mach_task_self_,
         &raw mut start,
         &raw mut size,
         VM_REGION_BASIC_INFO_64,
         info.as_mut_ptr(),
         &raw mut count,
         &raw mut object,
      )
   };
   (status == 0 && start <= addr && addr - start < size).then_some(info[0])
}

#[cfg(unix)]
unsafe fn swap_protected(
   writes: &[(usize, usize)],
   page_size: usize,
   restore: &[(usize, c_int)],
) -> Result<Vec<usize>, crate::Error> {
   let protect = |page: usize, prot: c_int| {
      if unsafe { libc::mprotect(page as *mut c_void, page_size, prot) } == 0 {
         Ok(())
      } else {
         Err(crate::Error::Protect {
            addr:   page,
            source: std::io::Error::last_os_error(),
         })
      }
   };

   let _serial = PROTECT
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
   for (done, &(page, prot)) in restore.iter().enumerate() {
      if let Err(err) = protect(page, prot | libc::PROT_WRITE) {
         for &(page, prot) in &restore[..done] {
            let _ = protect(page, prot);
         }
         return Err(err);
      }
   }
   let previous = writes
      .iter()
      .map(|&(slot, value)| {
         unsafe { AtomicUsize::from_ptr(slot as *mut usize) }.swap(value, Ordering::AcqRel)
      })
      .collect();
   for &(page, prot) in restore {
      let _ = protect(page, prot);
   }
   Ok(previous)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
impl Image<'static> {
   pub unsafe fn loaded() -> Vec<Self> {
      #[allow(
         clippy::cast_possible_truncation,
         reason = "ElfW(Addr) is pointer-sized, so these casts are lossless on every target"
      )]
      unsafe extern "C" fn visit(
         info: *mut libc::dl_phdr_info,
         _size: usize,
         out: *mut c_void,
      ) -> c_int {
         let (info, images) = unsafe { (&*info, &mut *out.cast::<Vec<Image<'static>>>()) };
         let bias = info.dlpi_addr as usize;
         let headers = if info.dlpi_phdr.is_null() {
            &[][..]
         } else {
            unsafe { slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum)) }
         };
         let mut path = if info.dlpi_name.is_null() {
            String::new()
         } else {
            unsafe { CStr::from_ptr(info.dlpi_name) }
               .to_string_lossy()
               .into_owned()
         };
         if path.is_empty()
            && images.is_empty()
            && let Ok(exe) = std::fs::read_link("/proc/self/exe")
         {
            path = exe.to_string_lossy().into_owned();
         }

         let mut image = Image {
            path,
            format: Format::Elf,
            build_id: None,
            segments: Vec::new(),
            eh_frame_hdr: None,
            arm_exidx: None,
            pdata: None,
            pointer_width: size_of::<usize>(),
            function_starts: None,
            data_hits: DataHits::default(),
         };
         for header in headers {
            let addr = bias + header.p_vaddr as usize;
            let len = header.p_memsz as usize;
            let bytes = || unsafe { slice::from_raw_parts(addr as *const u8, len) };
            match header.p_type {
               libc::PT_LOAD if header.p_flags & PF_R != 0 => {
                  image.segments.push(Segment {
                     addr,
                     bytes: Cow::Borrowed(bytes()),
                     executable: header.p_flags & PF_X != 0,
                     writable: header.p_flags & PF_W != 0,
                  });
               },
               libc::PT_NOTE if image.build_id.is_none() => {
                  image.build_id = BuildId::from_notes(bytes());
               },
               libc::PT_GNU_EH_FRAME => image.eh_frame_hdr = Some(addr),
               PT_ARM_EXIDX => image.arm_exidx = Some((addr, len)),
               _ => {},
            }
         }
         images.push(image);
         0
      }

      let mut images = Vec::new();
      unsafe { libc::dl_iterate_phdr(Some(visit), (&raw mut images).cast()) };
      images
   }
}

#[cfg(all(unix, not(target_vendor = "apple")))]
impl Image<'static> {
   pub unsafe fn swap_words(&self, writes: &[(usize, usize)]) -> Result<Vec<usize>, crate::Error> {
      unsafe { swap_words(writes) }
   }
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub unsafe fn swap_words(writes: &[(usize, usize)]) -> Result<Vec<usize>, crate::Error> {
   let page_size = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096);
   let mut pages = writes
      .iter()
      .map(|&(slot, _)| slot & !(page_size - 1))
      .collect::<Vec<usize>>();
   pages.sort_unstable();
   pages.dedup();

   let maps = std::fs::read_to_string("/proc/self/maps")
      .map_err(|source| crate::Error::Protect { addr: 0, source })?;
   let restore = pages
      .iter()
      .map(|&page| Some((page, protection(&maps, page)?)))
      .collect::<Option<Vec<(usize, c_int)>>>()
      .ok_or_else(|| {
         crate::Error::Unmapped {
            addr: pages.first().copied().unwrap_or(0),
         }
      })?;
   unsafe { swap_protected(writes, page_size, &restore) }
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn protection(maps: &str, addr: usize) -> Option<c_int> {
   maps.lines().find_map(|line| {
      let mut fields = line.split_ascii_whitespace();
      let (start, end) = fields.next()?.split_once('-')?;
      let range = usize::from_str_radix(start, 16).ok()?..usize::from_str_radix(end, 16).ok()?;
      let perms = fields.next()?.as_bytes();
      range.contains(&addr).then(|| {
         [
            (b'r', libc::PROT_READ),
            (b'w', libc::PROT_WRITE),
            (b'x', libc::PROT_EXEC),
         ]
         .iter()
         .zip(perms)
         .filter(|((flag, _), perm)| flag == *perm)
         .fold(libc::PROT_NONE, |prot, ((_, bit), _)| prot | bit)
      })
   })
}

#[cfg(windows)]
pub(crate) mod win32 {
   use std::ffi::c_void;

   pub const PAGE_EXECUTE_READWRITE: u32 = 0x40;
   pub const MEM_COMMIT_RESERVE: u32 = 0x3000;
   pub const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
   pub const IMAGE_SCN_MEM_READ: u32 = 0x4000_0000;
   pub const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;

   #[repr(C)]
   pub struct SystemInfo {
      pub arch_or_oem: u32,
      pub page_size:   u32,
      pub _rest:       [u8; 40],
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      pub fn GetCurrentProcess() -> *mut c_void;
      pub fn ReadProcessMemory(
         process: *mut c_void,
         addr: *const c_void,
         buffer: *mut c_void,
         size: usize,
         read: *mut usize,
      ) -> i32;
      pub fn GetSystemInfo(info: *mut SystemInfo);
      #[cfg(target_arch = "aarch64")]
      pub fn FlushInstructionCache(process: *mut c_void, addr: *const c_void, size: usize) -> i32;
      pub fn VirtualAlloc(addr: *const c_void, size: usize, kind: u32, protect: u32)
      -> *mut c_void;
      pub fn VirtualProtect(
         addr: *mut c_void,
         size: usize,
         new_protect: u32,
         old_protect: *mut u32,
      ) -> i32;
      pub fn K32EnumProcessModules(
         process: *mut c_void,
         modules: *mut *mut c_void,
         cb: u32,
         needed: *mut u32,
      ) -> i32;
      pub fn K32GetModuleFileNameExW(
         process: *mut c_void,
         module: *mut c_void,
         filename: *mut u16,
         size: u32,
      ) -> u32;
   }
}

#[cfg(windows)]
impl Image<'static> {
   #[must_use]
   pub unsafe fn loaded() -> Vec<Self> {
      let process = unsafe { win32::GetCurrentProcess() };
      let mut needed = 0u32;
      let mut handles = vec![std::ptr::null_mut::<c_void>(); 256];
      loop {
         let cb = u32::try_from(handles.len() * size_of::<*mut c_void>()).unwrap_or(u32::MAX);
         let ok = unsafe {
            win32::K32EnumProcessModules(process, handles.as_mut_ptr(), cb, &raw mut needed)
         };
         if ok == 0 {
            return Vec::new();
         }
         let count = (needed as usize) / size_of::<*mut c_void>();
         if count <= handles.len() {
            handles.truncate(count);
            break;
         }
         handles.resize(count, std::ptr::null_mut());
      }

      handles
         .into_iter()
         .filter_map(|handle| {
            unsafe { Self::from_hmodule(process, handle) }
         })
         .collect()
   }

   unsafe fn from_hmodule(process: *mut c_void, module: *mut c_void) -> Option<Self> {
      let base = module as usize;
      if base == 0 {
         return None;
      }
      let mut name_buf = [0u16; 1024];
      let name_len = unsafe {
         win32::K32GetModuleFileNameExW(
            process,
            module,
            name_buf.as_mut_ptr(),
            u32::try_from(name_buf.len()).ok()?,
         )
      } as usize;
      let path = OsString::from_wide(&name_buf[..name_len])
         .to_string_lossy()
         .into_owned();

      let dos = unsafe { slice::from_raw_parts(base as *const u8, 64) };
      if &dos[0..2] != b"MZ" {
         return None;
      }
      let pe_off = usize::try_from(u32::from_le_bytes(dos[0x3C..0x40].try_into().ok()?)).ok()?;
      let nt = unsafe { slice::from_raw_parts((base + pe_off) as *const u8, 24) };
      if &nt[0..4] != b"PE\0\0" {
         return None;
      }
      let nsec = usize::from(u16::from_le_bytes(nt[6..8].try_into().ok()?));
      let opt_size = usize::from(u16::from_le_bytes(nt[20..22].try_into().ok()?));
      let opt = unsafe { slice::from_raw_parts((base + pe_off + 24) as *const u8, opt_size) };
      let magic = u16::from_le_bytes(opt.get(0..2)?.try_into().ok()?);
      let (pointer_width, pdata) = match magic {
         0x020B => {
            let machine = u16::from_le_bytes(nt[4..6].try_into().ok()?);
            let pdata = opt.get(136..144).and_then(|dir| {
               let rva = usize::try_from(u32::from_le_bytes(dir[0..4].try_into().ok()?)).ok()?;
               let len = usize::try_from(u32::from_le_bytes(dir[4..8].try_into().ok()?)).ok()?;
               Pdata::new(machine, base, base + rva, len)
            });
            (8, pdata)
         },
         0x010B => (4, None),
         _ => return None,
      };

      let sec_table = base + pe_off + 24 + opt_size;
      let raw_secs = unsafe { slice::from_raw_parts(sec_table as *const u8, nsec * 40) };
      let mut segments = Vec::with_capacity(nsec);
      for hdr in raw_secs.as_chunks::<40>().0 {
         let vsize = usize::try_from(u32::from_le_bytes(hdr[8..12].try_into().ok()?)).ok()?;
         let va = usize::try_from(u32::from_le_bytes(hdr[12..16].try_into().ok()?)).ok()?;
         let chars = u32::from_le_bytes(hdr[36..40].try_into().ok()?);
         if vsize == 0 || chars & win32::IMAGE_SCN_MEM_READ == 0 {
            continue;
         }
         let addr = base + va;
         let bytes = unsafe { slice::from_raw_parts(addr as *const u8, vsize) };
         segments.push(Segment {
            addr,
            bytes: Cow::Borrowed(bytes),
            executable: chars & win32::IMAGE_SCN_MEM_EXECUTE != 0,
            writable: chars & win32::IMAGE_SCN_MEM_WRITE != 0,
         });
      }

      Some(Self {
         path,
         format: Format::Pe,
         build_id: None,
         segments,
         eh_frame_hdr: None,
         arm_exidx: None,
         pdata,
         pointer_width,
         function_starts: None,
         data_hits: DataHits::default(),
      })
   }

   pub unsafe fn swap_words(&self, writes: &[(usize, usize)]) -> Result<Vec<usize>, crate::Error> {
      unsafe { swap_words(writes) }
   }
}

#[cfg(windows)]
pub unsafe fn swap_words(writes: &[(usize, usize)]) -> Result<Vec<usize>, crate::Error> {
   let mut info = win32::SystemInfo {
      arch_or_oem: 0,
      page_size:   4096,
      _rest:       [0; 40],
   };
   unsafe { win32::GetSystemInfo(&raw mut info) };
   let page_size = (info.page_size as usize).max(4096);

   let mut pages = writes
      .iter()
      .map(|&(slot, _)| slot & !(page_size - 1))
      .collect::<Vec<usize>>();
   pages.sort_unstable();
   pages.dedup();

   let _serial = PROTECT
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
   let mut restore = Vec::with_capacity(pages.len());
   for page in pages {
      let mut old = 0u32;
      if unsafe {
         win32::VirtualProtect(
            page as *mut c_void,
            page_size,
            win32::PAGE_EXECUTE_READWRITE,
            &raw mut old,
         )
      } == 0
      {
         for &(done, prot) in &restore {
            let mut ignored = 0u32;
            unsafe {
               win32::VirtualProtect(done as *mut c_void, page_size, prot, &raw mut ignored);
            }
         }
         return Err(crate::Error::Protect {
            addr:   page,
            source: std::io::Error::last_os_error(),
         });
      }
      restore.push((page, old));
   }

   let previous = writes
      .iter()
      .map(|&(slot, value)| {
         unsafe { AtomicUsize::from_ptr(slot as *mut usize) }.swap(value, Ordering::AcqRel)
      })
      .collect();

   for (page, prot) in restore {
      let mut ignored = 0u32;
      unsafe { win32::VirtualProtect(page as *mut c_void, page_size, prot, &raw mut ignored) };
   }
   Ok(previous)
}

#[cfg(any(unix, windows))]
impl Image<'static> {
   pub unsafe fn write_code(&self, addr: usize, bytes: &[u8]) -> Result<(), crate::Error> {
      const WORD: usize = size_of::<usize>();
      let span = addr..addr + bytes.len();
      let mut writes = Vec::new();
      for word in (span.start & !(WORD - 1)..span.end).step_by(WORD) {
         let mut current: [u8; WORD] = self
            .read(word, WORD)
            .and_then(|current| current.try_into().ok())
            .ok_or(crate::Error::Unmapped { addr: word })?;
         for (at, byte) in (word..).zip(&mut current) {
            if span.contains(&at) {
               *byte = bytes[at - span.start];
            }
         }
         writes.push((word, usize::from_le_bytes(current)));
      }
      unsafe { self.swap_words(&writes) }?;
      #[cfg(all(any(target_os = "linux", windows), target_arch = "aarch64"))]
      unsafe {
         flush_icache(addr, bytes.len());
      }
      Ok(())
   }

   #[cfg(arm64_desktop)]
   pub unsafe fn hook_call(
      &self,
      site: usize,
      _prefix: &[u8],
      _detour: usize,
   ) -> Result<usize, crate::Error> {
      Err(crate::Error::Attach {
         backend: "call",
         target:  site,
         message: "arm64 code has no x86 call sites".to_owned(),
      })
   }

   #[cfg(x86_desktop)]
   pub unsafe fn hook_call(
      &self,
      site: usize,
      prefix: &[u8],
      detour: usize,
   ) -> Result<usize, crate::Error> {
      const CALL: u8 = 0xE8;
      const CALL_LEN: usize = 5;
      const NOP: u8 = 0x90;
      let refuse = |message: &str| {
         crate::Error::Attach {
            backend: "call",
            target:  site,
            message: message.to_owned(),
         }
      };
      let call = self
         .read(site, 6)
         .or_else(|| self.read(site, CALL_LEN))
         .ok_or(crate::Error::Unmapped { addr: site })?;
      let (len, target) = match call {
         [CALL, ..] | [0xFF, 0x15, ..] => {
            crate::x86::call_target(self, call, site).ok_or_else(|| refuse("not a call"))?
         },
         _ => return Err(refuse("not a call rel32 or through a slot")),
      };
      let next = site + CALL_LEN;

      let mut code = prefix.to_vec();
      code.extend(absolute_jump(detour));
      let island = self
         .island(next, code.len())
         .ok_or_else(|| refuse("no memory within reach of the call"))?;
      unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), island as *mut u8, code.len()) };
      let rel = relative(next, island).ok_or_else(|| refuse("the island is out of reach"))?;
      let mut patch = vec![CALL];
      patch.extend(rel.to_le_bytes());
      patch.resize(len, NOP);
      unsafe { self.write_code(site, &patch) }?;
      Ok(target)
   }

   #[cfg(x86_desktop)]
   fn island(&self, next: usize, len: usize) -> Option<usize> {
      const STEP: usize = 0x1_0000;
      const REACH: usize = 0x7000_0000;

      let low = self
         .segments
         .iter()
         .map(|segment| segment.addr)
         .min()
         .unwrap_or(next)
         & !(STEP - 1);
      (1..REACH / STEP)
         .filter_map(|k| low.checked_sub(k * STEP))
         .take_while(|&at| relative(next, at).is_some())
         .find_map(|at| {
            let got = alloc_exec(at, len)?;
            if relative(next, got).is_some() {
               return Some(got);
            }
            free_exec(got, len);
            None
         })
   }

   #[cfg(x86_desktop)]
   pub unsafe fn hook_branch(
      &self,
      site: usize,
      len: usize,
      code: &[u8],
      exits: &[(usize, usize)],
   ) -> Result<(), crate::Error> {
      const JUMP: u8 = 0xE9;
      const JUMP_LEN: usize = 5;
      const NOP: u8 = 0x90;

      let refuse = |message: &str| {
         crate::Error::Attach {
            backend: "branch",
            target:  site,
            message: message.to_owned(),
         }
      };
      if len < JUMP_LEN {
         return Err(refuse("too few bytes for a jump"));
      }
      let next = site + JUMP_LEN;
      let island = self
         .island(next, code.len())
         .ok_or_else(|| refuse("no memory within reach of the branch"))?;
      let mut code = code.to_vec();
      for &(at, to) in exits {
         let rel = relative(island + at + 4, to).ok_or_else(|| refuse("an exit is out of reach"))?;
         code
            .get_mut(at..at + 4)
            .ok_or_else(|| refuse("an exit lies outside the code"))?
            .copy_from_slice(&rel.to_le_bytes());
      }
      unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), island as *mut u8, code.len()) };
      let rel = relative(next, island).ok_or_else(|| refuse("the island is out of reach"))?;
      let mut patch = vec![JUMP];
      patch.extend(rel.to_le_bytes());
      patch.resize(len, NOP);
      unsafe { self.write_code(site, &patch) }
   }
}

#[cfg(x86_desktop)]
fn relative(next: usize, to: usize) -> Option<i32> {
   i32::try_from(i64::try_from(to).ok()? - i64::try_from(next).ok()?).ok()
}

#[cfg(any(x86_desktop, arm64_desktop))]
impl Image<'static> {
   pub unsafe fn hook_entry(&self, addr: usize, detour: usize) -> Result<usize, crate::Error> {
      use crate::Hook as _;

      let (target, detour) = self.hook_targets(addr, detour)?;
      let hook = unsafe { crate::Inline::attach(target, detour) }?;
      Ok(hook.original().addr().get())
   }

   #[cfg(arm64_desktop)]
   pub unsafe fn hook_entry_with_fallback(
      &self,
      addr: usize,
      detour: usize,
   ) -> Result<usize, crate::Error> {
      use std::sync::atomic::AtomicPtr;

      use crate::Hook as _;

      let slot = Box::leak(Box::new(AtomicPtr::new(std::ptr::null_mut())));
      let stub = jit_copy(&crate::arm64::pass_x3_stub(
         detour,
         std::ptr::from_ref(slot).addr(),
      ))
      .ok_or_else(|| {
         crate::Error::Attach {
            backend: "inline",
            target:  addr,
            message: "no memory for the detour stub".to_owned(),
         }
      })?;
      let (target, stub) = self.hook_targets(addr, stub)?;
      let hook = unsafe { crate::Inline::attach_into(target, stub, slot) }?;
      Ok(hook.original().addr().get())
   }

   #[cfg(arm64_desktop)]
   pub unsafe fn hook_sret_entry(
      &self,
      addr: usize,
      detour: usize,
      return_arg: Option<u32>,
   ) -> Result<usize, crate::Error> {
      unsafe { self.hook_through(addr, &crate::arm64::sret_callee(detour, return_arg)) }
   }

   #[cfg(arm64_desktop)]
   pub unsafe fn hook_sret_entry_full(
      &self,
      addr: usize,
      detour: usize,
   ) -> Result<usize, crate::Error> {
      unsafe { self.hook_through(addr, &crate::arm64::sret_callee_full(detour)) }
   }

   #[cfg(arm64_desktop)]
   unsafe fn hook_through(&self, addr: usize, entry: &[u8]) -> Result<usize, crate::Error> {
      use crate::Hook as _;

      let no_memory = || {
         crate::Error::Attach {
            backend: "inline",
            target:  addr,
            message: "no memory for the sret thunks".to_owned(),
         }
      };
      let entry = jit_copy(entry).ok_or_else(no_memory)?;
      let (target, entry) = self.hook_targets(addr, entry)?;
      let hook = unsafe { crate::Inline::attach(target, entry) }?;
      if let Some(original) = sret_caller(hook.original().addr().get()) {
         return Ok(original);
      }
      unsafe { hook.detach() }?;
      Err(no_memory())
   }

   pub(crate) fn hook_targets(
      &self,
      addr: usize,
      detour: usize,
   ) -> Result<(NonNull<c_void>, NonNull<c_void>), crate::Error> {
      let target = NonNull::new(addr as *mut c_void)
         .filter(|_| self.is_code(addr))
         .ok_or(crate::Error::Unmapped { addr })?;
      let detour =
         NonNull::new(detour as *mut c_void).ok_or(crate::Error::Unmapped { addr: detour })?;
      Ok((target, detour))
   }
}

#[cfg(arm64_desktop)]
#[must_use]
pub fn sret_caller(target: usize) -> Option<usize> {
   jit_copy(&crate::arm64::sret_caller(target))
}

#[cfg(not(arm64_desktop))]
#[must_use]
pub const fn sret_caller(_target: usize) -> Option<usize> {
   None
}

#[cfg(arm64_desktop)]
#[must_use]
pub fn sret_callee(detour: usize) -> Option<usize> {
   jit_copy(&crate::arm64::sret_callee(detour, None))
}

#[cfg(not(arm64_desktop))]
#[must_use]
pub const fn sret_callee(_detour: usize) -> Option<usize> {
   None
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) fn jit_copy(code: &[u8]) -> Option<usize> {
   use std::sync::{
      Mutex,
      PoisonError,
   };

   const SLAB_SIZE: usize = 16 * 1024;
   struct Slab {
      base: usize,
      used: usize,
      cap:  usize,
   }
   static POOL: Mutex<Option<Slab>> = Mutex::new(None);

   let aligned = code.len().next_multiple_of(8);
   let mut pool = POOL.lock().unwrap_or_else(PoisonError::into_inner);
   let needs_new = pool
      .as_ref()
      .is_none_or(|slab| slab.used.saturating_add(aligned) > slab.cap);
   if needs_new {
      let cap = aligned.max(SLAB_SIZE);
      let page = unsafe {
         libc::mmap(
            std::ptr::null_mut(),
            cap,
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT,
            -1,
            0,
         )
      };
      if page == libc::MAP_FAILED {
         return None;
      }
      *pool = Some(Slab {
         base: page as usize,
         used: 0,
         cap,
      });
   }
   let slab = pool.as_mut()?;
   let dst = (slab.base + slab.used) as *mut u8;
   slab.used += aligned;
   drop(pool);
   unsafe {
      libc::pthread_jit_write_protect_np(0);
      std::ptr::copy_nonoverlapping(code.as_ptr(), dst, code.len());
      libc::pthread_jit_write_protect_np(1);
      sys_icache_invalidate(dst.cast(), code.len());
   }
   Some(dst as usize)
}

#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
unsafe fn flush_icache(addr: usize, len: usize) {
   unsafe extern "C" {
      fn __clear_cache(start: *mut std::ffi::c_char, end: *mut std::ffi::c_char);
   }
   unsafe { __clear_cache(addr as *mut _, (addr + len) as *mut _) };
}

#[cfg(all(windows, target_arch = "aarch64"))]
unsafe fn flush_icache(addr: usize, len: usize) {
   unsafe { win32::FlushInstructionCache(win32::GetCurrentProcess(), addr as *const c_void, len) };
}

#[cfg(all(any(target_os = "linux", windows), target_arch = "aarch64"))]
pub(crate) fn jit_copy(code: &[u8]) -> Option<usize> {
   use std::sync::{
      Mutex,
      PoisonError,
   };

   const SLAB_SIZE: usize = 16 * 1024;
   struct Slab {
      base: usize,
      used: usize,
      cap:  usize,
   }
   static POOL: Mutex<Option<Slab>> = Mutex::new(None);

   let aligned = (code.len() + 7) & !7;
   let mut pool = POOL.lock().unwrap_or_else(PoisonError::into_inner);
   let needs_new = pool
      .as_ref()
      .is_none_or(|slab| slab.used.saturating_add(aligned) > slab.cap);
   if needs_new {
      let cap = aligned.max(SLAB_SIZE);
      #[cfg(windows)]
      let page = alloc_exec(0, cap)?;
      #[cfg(target_os = "linux")]
      let page = {
         let page = unsafe {
            libc::mmap(
               std::ptr::null_mut(),
               cap,
               libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
               libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
               -1,
               0,
            )
         };
         if page == libc::MAP_FAILED {
            return None;
         }
         page as usize
      };
      *pool = Some(Slab {
         base: page,
         used: 0,
         cap,
      });
   }
   let slab = pool.as_mut()?;
   let dst = (slab.base + slab.used) as *mut u8;
   slab.used += aligned;
   drop(pool);
   unsafe {
      std::ptr::copy_nonoverlapping(code.as_ptr(), dst, code.len());
      flush_icache(dst as usize, code.len());
   }
   Some(dst as usize)
}

impl Image<'_> {
   #[must_use]
   pub fn file_name(&self) -> &str {
      Path::new(&self.path)
         .file_name()
         .and_then(|name| name.to_str())
         .unwrap_or(&self.path)
   }

   #[must_use]
   pub fn scan(&self, pattern: Pattern) -> Vec<usize> {
      self
         .segments
         .iter()
         .filter(|segment| segment.executable)
         .flat_map(|segment| {
            pattern
               .find_in(&segment.bytes)
               .into_iter()
               .map(|offset| segment.addr + offset)
         })
         .collect()
   }

   #[must_use]
   pub fn rip_refs(&self, targets: std::ops::Range<usize>) -> Vec<(usize, usize)> {
      let mut found = Vec::new();
      for segment in self.segments.iter().filter(|segment| segment.executable) {
         for (offset, window) in segment.bytes.windows(4).enumerate() {
            let rel = i32::from_le_bytes([window[0], window[1], window[2], window[3]]);
            let field = segment.addr + offset;
            if let Some(target) = (field + 4).checked_add_signed(rel as isize)
               && targets.contains(&target)
            {
               found.push((field, target));
            }
         }
      }
      found
   }

   #[must_use]
   pub fn find_bytes(&self, needle: &[u8]) -> Vec<usize> {
      self.find_in(needle, |_| true)
   }

   #[must_use]
   pub fn find_data(&self, needle: &[u8]) -> Vec<usize> {
      let lock = || {
         self
            .data_hits
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
      };
      if let Some(hits) = lock().get(needle) {
         return hits.clone();
      }
      let hits = self.find_in(needle, |segment| {
         self.format != Format::MachO || !segment.executable
      });
      lock().insert(needle.into(), hits.clone());
      hits
   }

   pub fn find_bytes_iter<'a>(&'a self, needle: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
      self.segments.iter().flat_map(move |segment| {
         memmem::find_iter(&segment.bytes, needle).map(move |offset| segment.addr + offset)
      })
   }

   #[must_use]
   pub fn pointers_to(&self, target: usize) -> Vec<usize> {
      let width = self.pointer_width;
      self
         .find_in(&target.to_le_bytes()[..width], |segment| {
            !segment.executable
         })
         .into_iter()
         .filter(|slot| slot % width == 0)
         .collect()
   }

   fn find_in(&self, needle: &[u8], keep: impl Fn(&Segment<'_>) -> bool) -> Vec<usize> {
      const PIECE: usize = 8 << 20;
      self.find_in_pieces(needle, keep, PIECE)
   }

   fn find_in_pieces(
      &self,
      needle: &[u8],
      keep: impl Fn(&Segment<'_>) -> bool,
      piece: usize,
   ) -> Vec<usize> {
      let finder = &memmem::Finder::new(needle);
      let segments = self
         .segments
         .iter()
         .filter(|segment| keep(segment))
         .collect::<Vec<_>>();
      if needle.is_empty() {
         return segments
            .iter()
            .flat_map(|segment| finder.find_iter(&segment.bytes).map(|at| segment.addr + at))
            .collect();
      }
      let pieces = segments
         .iter()
         .enumerate()
         .flat_map(|(index, segment)| {
            let len = segment.bytes.len();
            (0..len)
               .step_by(piece.max(1))
               .map(move |start| (index, start, start.saturating_add(piece).min(len)))
         })
         .collect::<Vec<_>>();
      let scan = |&(index, _, end): &(usize, usize, usize), from: usize| -> Vec<usize> {
         let bytes: &[u8] = &segments[index].bytes;
         let to = (end + needle.len() - 1).min(bytes.len());
         bytes.get(from..to).map_or_else(Vec::new, |hay| {
            finder.find_iter(hay).map(|at| from + at).collect()
         })
      };
      let found = pieces
         .iter()
         .map(|_| std::sync::OnceLock::new())
         .collect::<Vec<std::sync::OnceLock<Vec<usize>>>>();
      let taken = std::sync::atomic::AtomicUsize::new(0);
      let work = || {
         loop {
            let at = taken.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(piece) = pieces.get(at) else {
               break;
            };
            drop(found[at].set(scan(piece, piece.1)));
         }
      };
      let kept = segments
         .iter()
         .map(|segment| segment.bytes.len())
         .sum::<usize>();
      std::thread::scope(|scope| {
         for _ in 1..SEARCH_THREADS.min(kept.div_ceil(piece.max(1))) {
            drop(std::thread::Builder::new().spawn_scoped(scope, work));
         }
         work();
      });

      let mut out = Vec::new();
      let mut next = 0;
      for (piece, found) in pieces.iter().zip(&found) {
         let &(index, start, _) = piece;
         if start == 0 {
            next = 0;
         }
         let rescanned;
         let hits = match found.get() {
            Some(hits) if hits.first().is_none_or(|&hit| hit >= next) => hits,
            _ => {
               rescanned = scan(piece, start.max(next));
               &rescanned
            },
         };
         if let Some(&last) = hits.last() {
            next = last + needle.len();
         }
         out.extend(hits.iter().map(|hit| segments[index].addr + hit));
      }
      out
   }

   #[must_use]
   pub fn read(&self, addr: usize, len: usize) -> Option<&[u8]> {
      let segment = self
         .segments
         .iter()
         .find(|segment| segment.contains(addr))?;
      let offset = addr - segment.addr;
      segment.bytes.get(offset..offset + len)
   }

   #[must_use]
   pub fn read_usize(&self, addr: usize) -> Option<usize> {
      let bytes = self.read(addr, self.pointer_width)?;
      let mut word = [0u8; 8];
      word[..bytes.len()].copy_from_slice(bytes);
      usize::try_from(u64::from_le_bytes(word)).ok()
   }

   #[must_use]
   pub fn read_u32(&self, addr: usize) -> Option<u32> {
      Some(u32::from_le_bytes(self.read(addr, 4)?.try_into().ok()?))
   }

   #[must_use]
   pub fn is_code(&self, addr: usize) -> bool {
      self
         .segments
         .iter()
         .any(|segment| segment.executable && segment.contains(addr))
   }

   #[must_use]
   pub fn functions(&self) -> Vec<(usize, usize)> {
      let mut found = Vec::new();
      let starts: Vec<usize> = if let Some(starts) = &self.function_starts {
         starts.starts(self).to_vec()
      } else if let Some(pdata) = self.pdata {
         found.extend((0..pdata.count()).filter_map(|index| pdata.bounds(self, index)));
         found.sort_unstable();
         return found;
      } else if let Some((base, len)) = self.arm_exidx {
         (0..len / 8)
            .filter_map(|index| {
               let at = base + index * 8;
               let prel31 = (self.read_u32(at)? << 1).cast_signed() >> 1;
               at.checked_add_signed(prel31 as isize)
            })
            .collect()
      } else if let Some(hdr) = self.eh_frame_hdr {
         let word = |at: usize| Some(i32::from_ne_bytes(self.read(at, 4)?.try_into().ok()?));
         let field = |at: usize| word(at).and_then(|rel| hdr.checked_add_signed(rel as isize));
         let count = word(hdr + 8).and_then(|count| usize::try_from(count).ok());
         for index in 0..count.unwrap_or(0) {
            let (Some(start), Some(fde)) =
               (field(hdr + 12 + index * 8), field(hdr + 16 + index * 8))
            else {
               continue;
            };
            if let Some(end) = self
               .fde_range(fde, start)
               .and_then(|len| start.checked_add(len))
            {
               found.push((start, end));
            }
         }
         found.sort_unstable();
         return found;
      } else {
         return found;
      };
      let section_end = |start: usize| {
         self
            .segments
            .iter()
            .find(|segment| segment.executable && segment.contains(start))
            .map(|segment| segment.addr + segment.bytes.len())
      };
      let mut starts = starts;
      starts.sort_unstable();
      starts.dedup();
      for (index, &start) in starts.iter().enumerate() {
         let Some(limit) = section_end(start) else {
            continue;
         };
         let end = starts.get(index + 1).copied().unwrap_or(limit).min(limit);
         found.push((start, end));
      }
      found
   }

   #[must_use]
   pub fn is_function(&self, addr: usize) -> bool {
      if self.function_starts.is_some() {
         return self.function_containing(addr) == Some(addr);
      }
      if self.arm_exidx.is_none() && self.eh_frame_hdr.is_none() && self.pdata.is_none() {
         return self.is_code(addr);
      }
      if self.arm_exidx.is_none()
         && self.pdata.is_none()
         && self.function_bounds(addr).is_none()
         && self
            .eh_frame_span()
            .is_some_and(|span| span.contains(&addr))
      {
         return self.is_code(addr);
      }
      let start = if self.arm_exidx.is_some() {
         addr & !1
      } else {
         addr
      };
      self.function_containing(start) == Some(start)
   }

   #[must_use]
   pub fn function_containing(&self, addr: usize) -> Option<usize> {
      if let Some(starts) = &self.function_starts {
         let starts = starts.starts(self);
         let index = starts
            .partition_point(|&start| start <= addr)
            .checked_sub(1)?;
         return Some(starts[index]);
      }

      if let Some(pdata) = self.pdata {
         return pdata.containing(self, addr).map(|(start, _)| start);
      }

      if let Some((base, len)) = self.arm_exidx {
         let start = |index: usize| {
            let at = base + index * 8;
            let prel31 = (self.read_u32(at)? << 1).cast_signed() >> 1;
            at.checked_add_signed(prel31 as isize)
         };
         return start(last_at_or_below(len / 8, start, addr)?);
      }

      self.eh_frame_entry(addr).map(|(start, _)| start)
   }

   #[must_use]
   pub fn function_bounds(&self, addr: usize) -> Option<(usize, usize)> {
      if let Some(starts) = &self.function_starts {
         let starts = starts.starts(self);
         let index = starts
            .partition_point(|&start| start <= addr)
            .checked_sub(1)?;
         let section = self
            .segments
            .iter()
            .find(|segment| segment.executable && segment.contains(starts[index]))?;
         let end = starts
            .get(index + 1)
            .copied()
            .unwrap_or(usize::MAX)
            .min(section.addr + section.bytes.len());
         return (addr < end).then_some((starts[index], end));
      }
      if let Some(pdata) = self.pdata {
         return pdata.containing(self, addr);
      }
      let (start, fde) = self.eh_frame_entry(addr)?;
      let end = start.checked_add(self.fde_range(fde, start)?)?;
      (addr < end).then_some((start, end))
   }

   fn eh_frame_span(&self) -> Option<std::ops::Range<usize>> {
      let hdr = self.eh_frame_hdr?;
      let (start, fde) = self.eh_frame_entry(usize::MAX)?;
      let first = i32::from_ne_bytes(self.read(hdr + 12, 4)?.try_into().ok()?);
      Some(hdr.checked_add_signed(first as isize)?..start.checked_add(self.fde_range(fde, start)?)?)
   }

   fn eh_frame_entry(&self, addr: usize) -> Option<(usize, usize)> {
      const UDATA4: u8 = 0x03;
      const SDATA4: u8 = 0x0B;
      const DATAREL_SDATA4: u8 = 0x3B;
      let hdr = self.eh_frame_hdr?;
      let &[1, frame_encoding, UDATA4, DATAREL_SDATA4] = self.read(hdr, 4)? else {
         return None;
      };
      if !matches!(frame_encoding & 0x0F, UDATA4 | SDATA4) {
         return None;
      }
      let word = |at: usize| Some(i32::from_ne_bytes(self.read(at, 4)?.try_into().ok()?));
      let field = |at: usize| word(at).and_then(|rel| hdr.checked_add_signed(rel as isize));
      let count = usize::try_from(word(hdr + 8)?).ok()?;
      let start = |index: usize| field(hdr + 12 + index * 8);
      let index = last_at_or_below(count, start, addr)?;
      Some((start(index)?, field(hdr + 16 + index * 8)?))
   }

   fn fde_range(&self, fde: usize, start: usize) -> Option<usize> {
      let cie = (fde + 4).checked_sub(self.read_u32(fde + 4)? as usize)?;
      if self.read_u32(cie)? >= 0xFFFF_FFF0 || self.read_u32(cie + 4)? != 0 {
         return None;
      }
      let mut at = cie + 9;
      let augmentation = self.read(cie + 9, 16)?;
      let augmentation = &augmentation[..augmentation.iter().position(|&b| b == 0)?];
      at += augmentation.len() + 1;
      self.uleb(&mut at)?;
      self.uleb(&mut at)?;
      if self.read(cie + 8, 1)? == [1] {
         at += 1;
      } else {
         self.uleb(&mut at)?;
      }
      let mut encoding = 0;
      if augmentation.first() == Some(&b'z') {
         self.uleb(&mut at)?;
         for &kind in &augmentation[1..] {
            if kind == b'S' {
               continue;
            }
            let enc = self.read(at, 1)?[0];
            at += 1;
            match kind {
               b'R' => encoding = enc,
               b'L' => {},
               b'P' => at += pointer_size(enc, self.pointer_width)?,
               _ => return None,
            }
         }
      }
      let size = pointer_size(encoding, self.pointer_width)?;
      let read = |at: usize| -> Option<i64> {
         let bytes = self.read(at, size)?;
         let mut word = [0u8; 8];
         word[..size].copy_from_slice(bytes);
         let raw = i64::from_le_bytes(word);
         Some(if encoding & 0x08 != 0 && size < 8 {
            raw << (64 - size * 8) >> (64 - size * 8)
         } else {
            raw
         })
      };
      let begin = match encoding & 0x70 {
         0x00 => usize::try_from(read(fde + 8)?).ok()?,
         0x10 => (fde + 8).checked_add_signed(isize::try_from(read(fde + 8)?).ok()?)?,
         _ => return None,
      };
      (begin == start).then_some(usize::try_from(read(fde + 8 + size)?).ok()?)
   }

   fn uleb(&self, at: &mut usize) -> Option<usize> {
      let (mut value, mut shift) = (0usize, 0);
      loop {
         let byte = self.read(*at, 1)?[0];
         *at += 1;
         value |= usize::from(byte & 0x7F).checked_shl(shift)?;
         shift += 7;
         if byte & 0x80 == 0 {
            return Some(value);
         }
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pdata {
   pub image_base: usize,
   pub addr:       usize,
   pub len:        usize,
   kind:           PdataKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PdataKind {
   X64,
   Arm64,
}

impl Pdata {
   const MACHINE_AMD64: u16 = 0x8664;
   const MACHINE_ARM64: u16 = 0xAA64;

   #[must_use]
   pub const fn new(machine: u16, image_base: usize, addr: usize, len: usize) -> Option<Self> {
      let kind = match machine {
         Self::MACHINE_AMD64 => PdataKind::X64,
         Self::MACHINE_ARM64 => PdataKind::Arm64,
         _ => return None,
      };
      let pdata = Self {
         image_base,
         addr,
         len,
         kind,
      };
      if addr == image_base || pdata.count() == 0 {
         return None;
      }
      Some(pdata)
   }

   #[must_use]
   pub const fn count(&self) -> usize {
      self.len / self.stride()
   }

   const fn stride(&self) -> usize {
      match self.kind {
         PdataKind::X64 => 12,
         PdataKind::Arm64 => 8,
      }
   }

   fn begin(&self, image: &Image<'_>, index: usize) -> Option<usize> {
      let rva = image.read_u32(self.addr + index * self.stride())?;
      Some(self.image_base + rva as usize)
   }

   #[must_use]
   pub fn bounds(&self, image: &Image<'_>, index: usize) -> Option<(usize, usize)> {
      let start = self.begin(image, index)?;
      let second = image.read_u32(self.addr + index * self.stride() + 4)?;
      let len = match self.kind {
         PdataKind::X64 => (second as usize).checked_sub(start - self.image_base)?,
         PdataKind::Arm64 => {
            match second & 3 {
               0 => (image.read_u32(self.image_base + second as usize)? & 0x3_FFFF) as usize * 4,
               1 | 2 => ((second >> 2) & 0x7FF) as usize * 4,
               _ => return None,
            }
         },
      };
      Some((start, start + len))
   }

   #[must_use]
   pub fn containing(&self, image: &Image<'_>, addr: usize) -> Option<(usize, usize)> {
      let index = last_at_or_below(self.count(), |index| self.begin(image, index), addr)?;
      let (start, end) = self.bounds(image, index)?;
      (addr < end).then_some((start, end))
   }
}

const fn pointer_size(encoding: u8, pointer_width: usize) -> Option<usize> {
   match encoding & 0x0F {
      0x00 => Some(pointer_width),
      0x02 | 0x0A => Some(2),
      0x03 | 0x0B => Some(4),
      0x04 | 0x0C => Some(8),
      _ => None,
   }
}

fn last_at_or_below(
   count: usize,
   start: impl Fn(usize) -> Option<usize>,
   addr: usize,
) -> Option<usize> {
   let (mut low, mut high) = (0, count);
   while low < high {
      let mid = low + (high - low) / 2;
      if start(mid)? <= addr {
         low = mid + 1;
      } else {
         high = mid;
      }
   }
   low.checked_sub(1)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[cfg(all(target_vendor = "apple", target_arch = "aarch64"))]
   std::arch::global_asm!(
      ".section __TEXT,__phoenix_test,regular,pure_instructions",
      ".p2align 14",
      ".globl _phoenix_test_answer",
      ".private_extern _phoenix_test_answer",
      "_phoenix_test_answer:",
      "mov w0, #1",
      "ret",
      ".p2align 14",
      ".text",
   );

   #[cfg(all(target_vendor = "apple", target_arch = "aarch64"))]
   #[test]
   fn write_code_rewrites_a_signed_function() {
      unsafe extern "C" {
         fn phoenix_test_answer() -> u32;
      }
      const TWO: [u8; 8] = [0x40, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6];

      let call = std::hint::black_box(phoenix_test_answer as unsafe extern "C" fn() -> u32);
      let addr = call as usize;
      let images = unsafe { Image::loaded() };
      let image = images
         .iter()
         .find(|image| image.is_code(addr))
         .expect("the test's own text");
      unsafe { image.write_code(addr, &TWO) }.expect("write_code");
      assert_eq!(unsafe { call() }, 2);
   }

   #[test]
   fn find_in_matches_serial_for_sparse_boundary_and_dense_results() {
      const LEN: usize = 16 << 20;
      const BASE: usize = 0x1000;
      let needle = b"aaa";
      for run in [0, 5, 1000] {
         let mut bytes = vec![0; LEN];
         bytes[1..4].copy_from_slice(needle);
         bytes[LEN / 2 - 1..LEN / 2 + run].fill(b'a');
         bytes[LEN - 3..].copy_from_slice(needle);
         let expected = memmem::find_iter(&bytes, needle)
            .map(|offset| BASE + offset)
            .collect::<Vec<_>>();
         let image = Image {
            path:            String::new(),
            format:          Format::MachO,
            build_id:        None,
            segments:        vec![Segment {
               addr:       BASE,
               bytes:      Cow::Owned(bytes),
               executable: false,
               writable:   false,
            }],
            eh_frame_hdr:    None,
            arm_exidx:       None,
            pdata:           None,
            pointer_width:   8,
            function_starts: None,
            data_hits:       DataHits::default(),
         };
         assert_eq!(image.find_in(needle, |_| true), expected);
      }
   }

   #[test]
   fn find_in_pieces_matches_serial_across_every_boundary() {
      let mut state = 0x9E37_79B9_u32;
      let mut text = |len: usize| {
         (0..len)
            .map(|_| {
               state ^= state << 13;
               state ^= state >> 17;
               state ^= state << 5;
               if state.is_multiple_of(3) { b'b' } else { b'a' }
            })
            .collect::<Vec<u8>>()
      };
      let segments = [(0x1000, 997), (0x9000, 0), (0xA000, 1500), (0xF000, 3)]
         .into_iter()
         .map(|(addr, len)| {
            Segment {
               addr,
               bytes: Cow::Owned(text(len)),
               executable: false,
               writable: false,
            }
         })
         .collect();
      let image = Image {
         path: String::new(),
         format: Format::MachO,
         build_id: None,
         segments,
         eh_frame_hdr: None,
         arm_exidx: None,
         pdata: None,
         pointer_width: 8,
         function_starts: None,
         data_hits: DataHits::default(),
      };
      for needle in [&b"a"[..], b"aa", b"aaa", b"abab", b"aabaa", &[b'a'; 20]] {
         let expected = image
            .segments
            .iter()
            .flat_map(|segment| {
               memmem::find_iter(&segment.bytes, needle).map(|at| segment.addr + at)
            })
            .collect::<Vec<_>>();
         for piece in [1, 2, 3, 5, 7, 19, 64, 1000, usize::MAX] {
            assert_eq!(
               image.find_in_pieces(needle, |_| true, piece),
               expected,
               "{needle:?} in {piece}-byte pieces"
            );
         }
      }
   }

   #[test]
   fn find_data_skips_code_on_mach_o() {
      let segment = |addr: usize, executable: bool| {
         Segment {
            addr,
            bytes: Cow::Owned(b"..anchor..".to_vec()),
            executable,
            writable: false,
         }
      };
      for (format, expected) in [
         (Format::MachO, vec![0x2002]),
         (Format::Pe, vec![0x1002, 0x2002]),
         (Format::Elf, vec![0x1002, 0x2002]),
      ] {
         let image = Image {
            path: String::new(),
            format,
            build_id: None,
            segments: vec![segment(0x1000, true), segment(0x2000, false)],
            eh_frame_hdr: None,
            arm_exidx: None,
            pdata: None,
            pointer_width: 8,
            function_starts: None,
            data_hits: DataHits::default(),
         };
         assert_eq!(image.find_bytes(b"anchor"), [0x1002, 0x2002]);
         assert_eq!(image.find_data(b"anchor"), expected);
      }
   }

   #[test]
   fn function_bounds_read_the_fde_range() {
      let mut bytes = vec![0u8; 0x100];
      let mut put = |at: usize, data: &[u8]| bytes[at..at + data.len()].copy_from_slice(data);
      put(0x00, &[1, 0x1B, 0x03, 0x3B, 0, 0, 0, 0, 1, 0, 0, 0]);
      put(0x0C, &0x1000_i32.to_le_bytes());
      put(0x10, &0x40_i32.to_le_bytes());
      put(0x20, &[
         0x10, 0, 0, 0, 0, 0, 0, 0, 1, b'z', b'R', 0, 1, 0x78, 0x10, 1, 0x1B,
      ]);
      put(0x40, &[0x14, 0, 0, 0, 0x24, 0, 0, 0]);
      put(0x48, &(0x2000_i32 - 0x1048).to_le_bytes());
      put(0x4C, &0x80_u32.to_le_bytes());
      let image = Image {
         path:            String::new(),
         format:          Format::Elf,
         build_id:        None,
         segments:        vec![Segment {
            addr:       0x1000,
            bytes:      Cow::Owned(bytes),
            executable: false,
            writable:   false,
         }],
         eh_frame_hdr:    Some(0x1000),
         arm_exidx:       None,
         pdata:           None,
         pointer_width:   8,
         function_starts: None,
         data_hits:       DataHits::default(),
      };
      assert_eq!(image.function_bounds(0x2010), Some((0x2000, 0x2080)));
      assert_eq!(image.function_bounds(0x2080), None);
      assert_eq!(image.function_containing(0x2080), Some(0x2000));
   }
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod sret_thunk_tests {
   #[derive(Clone, Copy, Debug, PartialEq, Eq)]
   #[repr(C)]
   struct Big([u64; 6]);

   type X86 = unsafe extern "C" fn(*mut Big, u64, u64, u64, u64, u64) -> *mut Big;
   type Native = extern "C" fn(u64, u64, u64, u64, u64) -> Big;

   const extern "C" fn native(one: u64, two: u64, three: u64, four: u64, five: u64) -> Big {
      Big([one, two, three, four, five, one + two + three + four + five])
   }

   const unsafe extern "C" fn x86_style(
      out: *mut Big,
      one: u64,
      two: u64,
      three: u64,
      four: u64,
      five: u64,
   ) -> *mut Big {
      unsafe { out.write(Big([five, four, three, two, one, 7])) };
      out
   }

   #[test]
   fn callers_and_callees_round_trip() {
      let caller = super::sret_caller(native as *const () as usize).expect("jit");
      let call = unsafe { std::mem::transmute::<usize, X86>(caller) };
      let mut out = Big([0; 6]);
      let back = unsafe { call(&raw mut out, 1, 2, 3, 4, 5) };
      assert_eq!(back, &raw mut out);
      assert_eq!(out, Big([1, 2, 3, 4, 5, 15]));

      let entry = super::sret_callee(x86_style as *const () as usize).expect("jit");
      let entered = unsafe { std::mem::transmute::<usize, Native>(entry) };
      assert_eq!(entered(1, 2, 3, 4, 5), Big([5, 4, 3, 2, 1, 7]));
   }

   type X86Full =
      unsafe extern "C" fn(*mut Big, u64, u64, u64, u64, u64, u64, u64, u64) -> *mut Big;
   type NativeFull = extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> Big;

   const extern "C" fn native_full(
      one: u64,
      two: u64,
      three: u64,
      four: u64,
      five: u64,
      six: u64,
      seven: u64,
      eight: u64,
   ) -> Big {
      Big([one, two, three, four, five + six + seven, eight])
   }

   const unsafe extern "C" fn x86_full(
      out: *mut Big,
      one: u64,
      two: u64,
      three: u64,
      four: u64,
      five: u64,
      six: u64,
      seven: u64,
      eight: u64,
   ) -> *mut Big {
      unsafe { out.write(Big([eight, seven, six, five, four + three + two, one])) };
      out
   }

   #[test]
   fn full_thunks_carry_the_eighth_argument() {
      let caller = super::sret_caller(native_full as *const () as usize).expect("jit");
      let call = unsafe { std::mem::transmute::<usize, X86Full>(caller) };
      let mut out = Big([0; 6]);
      let back = unsafe { call(&raw mut out, 1, 2, 3, 4, 5, 6, 7, 8) };
      assert_eq!(back, &raw mut out);
      assert_eq!(out, Big([1, 2, 3, 4, 18, 8]));

      let entry = super::jit_copy(&crate::arm64::sret_callee_full(
         x86_full as *const () as usize,
      ))
      .expect("jit");
      let entered = unsafe { std::mem::transmute::<usize, NativeFull>(entry) };
      assert_eq!(entered(1, 2, 3, 4, 5, 6, 7, 8), Big([8, 7, 6, 5, 9, 1]));
   }

   #[test]
   fn pass_x3_stub_forwards_args_and_fallback() {
      const extern "C" fn receive(a: u64, b: u64, c: u64, fallback: usize) -> u64 {
         a + b * 10 + c * 100 + (fallback as u64)
      }
      static SLOT: usize = 0x1234_5678;
      let stub = super::jit_copy(&crate::arm64::pass_x3_stub(
         receive as *const () as usize,
         std::ptr::from_ref(&SLOT).addr(),
      ))
      .expect("jit");
      let call = unsafe { std::mem::transmute::<usize, extern "C" fn(u64, u64, u64) -> u64>(stub) };
      assert_eq!(call(1, 2, 3), 1 + 20 + 300 + 0x1234_5678);
   }
}
