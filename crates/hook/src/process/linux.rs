use std::{
   borrow::Cow,
   ffi::{
      CStr,
      c_void,
   },
   fs,
   io,
   os::unix::fs::FileExt as _,
   ptr,
   slice,
};

use libc::{
   c_int,
   dl_phdr_info,
};

use super::still;
use crate::{
   Error,
   image::{
      BuildId,
      Format,
      FunctionTable,
      Image,
      MappedPart,
      Unwind,
   },
};

impl Image<'static> {
   #[must_use]
   pub unsafe fn loaded() -> Vec<Self> {
      unsafe extern "C" fn add(library: *mut dl_phdr_info, _: usize, images: *mut c_void) -> c_int {
         let images = unsafe { &mut *images.cast::<Vec<Image<'static>>>() };
         let image = unsafe { load_headers(&*library, images.is_empty()) };
         images.push(image);
         0
      }
      let mut images: Vec<Self> = Vec::new();
      unsafe { libc::dl_iterate_phdr(Some(add), (&raw mut images).cast()) };
      images
   }
}

unsafe fn load_headers(library: &dl_phdr_info, is_program: bool) -> Image<'static> {
   let named = (!library.dlpi_name.is_null()).then(|| unsafe { CStr::from_ptr(library.dlpi_name) });
   let mut path = named.unwrap_or_default().to_string_lossy().into_owned();
   if is_program && matches!(path.as_str(), "" | "/proc/self/exe") {
      path = fs::read_link("/proc/self/exe").unwrap_or_default().to_string_lossy().into_owned();
   }

   let mut image = Image::new(path, Format::Elf);
   if library.dlpi_phdr.is_null() {
      return image;
   }
   let headers = unsafe { slice::from_raw_parts(library.dlpi_phdr, usize::from(library.dlpi_phnum)) };
   for header in headers {
      let addr = library.dlpi_addr as usize + header.p_vaddr as usize;
      let bytes = || unsafe { slice::from_raw_parts(addr as *const u8, header.p_memsz as usize) };
      let allows = |flag: u32| header.p_flags & flag != 0;
      match header.p_type {
         libc::PT_LOAD if allows(libc::PF_R) => image.segments.push(MappedPart {
            addr,
            bytes: Cow::Borrowed(bytes()),
            holds_code: allows(libc::PF_X),
            writable: allows(libc::PF_W),
         }),
         libc::PT_NOTE => image.build_id = image.build_id.or_else(|| BuildId::out_of_notes(bytes())),
         libc::PT_GNU_EH_FRAME => image.table = FunctionTable::Unwind(Unwind::new(addr)),
         _ => {},
      }
   }
   image
}

fn allowed_at(maps: &str, addr: usize) -> Option<c_int> {
   const RIGHTS: [(u8, c_int); 3] = [(b'r', libc::PROT_READ), (b'w', libc::PROT_WRITE), (b'x', libc::PROT_EXEC)];

   let rights = maps.lines().find_map(|line| {
      let (pages, rest) = line.split_once(' ')?;
      let (from, to) = pages.split_once('-')?;
      let [from, to] = [from, to].map(|end| usize::from_str_radix(end, 16));
      (from.ok()?..to.ok()?).contains(&addr).then_some(rest.as_bytes())
   })?;
   Some(RIGHTS.iter().zip(rights).filter(|((letter, _), given)| letter == *given).map(|((_, flag), _)| flag).sum())
}

pub struct Writable {
   pages: Vec<(usize, c_int)>,
   size:  usize,
}

impl Writable {
   pub fn open(pages: &[usize], size: usize) -> Result<Self, Error> {
      let failed = |addr: usize| move |source: io::Error| Error::Protect { addr, source };
      let maps = fs::read_to_string("/proc/self/maps").map_err(failed(pages.first().copied().unwrap_or(0)))?;
      let mut known = Vec::with_capacity(pages.len());
      for &page in pages {
         known.push((page, allowed_at(&maps, page).ok_or(Error::Unmapped { addr: page })?));
      }

      let mut open = Self { pages: Vec::with_capacity(pages.len()), size };
      for (page, allowed) in known {
         protect(page, size, allowed | libc::PROT_WRITE).map_err(failed(page))?;
         open.pages.push((page, allowed));
      }
      Ok(open)
   }
}

impl Writable {
   pub fn with_others_still(&self, steps: &[(usize, usize)], write: impl FnOnce()) -> io::Result<()> {
      still::with_others_still(steps, write)
   }
}

impl Drop for Writable {
   fn drop(&mut self) {
      for &(page, allowed) in &self.pages {
         drop(protect(page, self.size, allowed));
      }
   }
}

fn protect(page: usize, size: usize, allowed: c_int) -> io::Result<()> {
   if unsafe { libc::mprotect(page as *mut c_void, size, allowed) } == 0 {
      return Ok(());
   }
   Err(io::Error::last_os_error())
}

pub unsafe fn write_new_code(at: usize, code: &[u8]) {
   unsafe { ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len()) };
   code_changed(at, code.len());
}

#[cfg(target_arch = "aarch64")]
pub fn code_changed(at: usize, len: usize) {
   use std::arch::asm;

   let sizes: usize;
   unsafe { asm!("mrs {}, ctr_el0", out(reg) sizes) };
   let lines = |shift: usize| {
      let line = 4 << (sizes >> shift & 15);
      (at - at % line..at + len).step_by(line)
   };
   lines(16).for_each(|line| unsafe { asm!("dc cvau, {}", in(reg) line) });
   unsafe { asm!("dsb ish") };
   lines(0).for_each(|line| unsafe { asm!("ic ivau, {}", in(reg) line) });
   unsafe { asm!("dsb ish", "isb") };
}

#[cfg(target_arch = "x86_64")]
pub const fn code_changed(_: usize, _: usize) {}

#[must_use]
pub fn copy_from_process(addr: usize, len: usize) -> Option<Vec<u8>> {
   let mut bytes: Vec<u8> = Vec::with_capacity(len);
   let to = libc::iovec { iov_base: bytes.as_mut_ptr().cast(), iov_len: len };
   let from = libc::iovec { iov_base: addr as *mut c_void, iov_len: len };
   let read = unsafe { libc::process_vm_readv(libc::getpid(), &raw const to, 1, &raw const from, 1, 0) };
   let locked_out = || matches!(io::Error::last_os_error().raw_os_error(), Some(libc::ENOSYS | libc::EPERM));
   if read < 0 && locked_out() {
      return read_through_file(addr, len);
   }
   let read = usize::try_from(read).ok().filter(|read| *read > 0)?;
   unsafe { bytes.set_len(read) };
   Some(bytes)
}

fn read_through_file(addr: usize, len: usize) -> Option<Vec<u8>> {
   let mut bytes = vec![0; len];
   let read = fs::File::open("/proc/self/mem").ok()?.read_at(&mut bytes, addr as u64).ok()?;
   bytes.truncate(read);
   (read > 0).then_some(bytes)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_line_of_the_memory_map_tells_the_rights() {
      let maps = "\
         55d000000000-55d000001000 rw-p 00000000 08:01 7   /opt/wxr\n\
         no line\n\
         7f0010000000-7f0010002000 r-xp 00001000 08:01 42   /usr/lib/libc.so\n\
         7f0010002000-7f0010003000 ---s 00000000 00:00 0";
      let (read, write, run) = (libc::PROT_READ, libc::PROT_WRITE, libc::PROT_EXEC);
      for (addr, allowed) in [
         (0x55D0_0000_0000, Some(read | write)),
         (0x55D0_0000_1000, None),
         (0x7F00_1000_0000, Some(read | run)),
         (0x7F00_1000_1FFF, Some(read | run)),
         (0x7F00_1000_2000, Some(0)),
         (0x7F00_1000_3000, None),
      ] {
         assert_eq!(allowed_at(maps, addr), allowed, "{addr:#x}");
      }
   }

   #[test]
   fn the_memory_file_reads_the_same() {
      let word = 0x1122_3344_u32;
      let at = (&raw const word).addr();
      assert_eq!(read_through_file(at, 4), Some(word.to_ne_bytes().to_vec()));
      assert_eq!(read_through_file(0x10, 4), None);
   }
}
