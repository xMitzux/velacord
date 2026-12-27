use std::{
   borrow::Cow,
   ffi::{
      CStr,
      c_void,
   },
   fs,
   io,
   ops::Range,
   ptr,
   slice,
};

use libc::{
   c_int,
   dl_phdr_info,
};

use crate::{
   Error,
   image::{
      BuildId,
      Format,
      FunctionTable,
      Image,
      Segment,
      Unwind,
   },
};

impl Image<'static> {
   #[must_use]
   pub unsafe fn loaded() -> Vec<Self> {
      unsafe extern "C" fn add(library: *mut dl_phdr_info, _: usize, images: *mut c_void) -> c_int {
         let images = unsafe { &mut *images.cast::<Vec<Image<'static>>>() };
         let image = unsafe { read_headers(&*library, images.is_empty()) };
         images.push(image);
         0
      }
      let mut images: Vec<Self> = Vec::new();
      unsafe { libc::dl_iterate_phdr(Some(add), (&raw mut images).cast()) };
      images
   }
}

unsafe fn read_headers(library: &dl_phdr_info, is_program: bool) -> Image<'static> {
   let named = (!library.dlpi_name.is_null()).then(|| unsafe { CStr::from_ptr(library.dlpi_name) });
   let mut path = named.unwrap_or_default().to_string_lossy().into_owned();
   if path.is_empty() && is_program {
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
         libc::PT_LOAD if allows(libc::PF_R) => image.segments.push(Segment {
            addr,
            bytes: Cow::Borrowed(bytes()),
            executable: allows(libc::PF_X),
            writable: allows(libc::PF_W),
         }),
         libc::PT_NOTE => image.build_id = image.build_id.or_else(|| BuildId::from_notes(bytes())),
         libc::PT_GNU_EH_FRAME => image.table = FunctionTable::Unwind(Unwind::new(addr)),
         _ => {},
      }
   }
   image
}

struct Mapping {
   pages:   Range<usize>,
   allowed: c_int,
}

fn mapping(line: &str) -> Option<Mapping> {
   let mut words = line.split(' ');
   let (from, to) = words.next()?.split_once('-')?;
   let flags = words.next()?;
   let known = [('r', libc::PROT_READ), ('w', libc::PROT_WRITE), ('x', libc::PROT_EXEC)];
   Some(Mapping {
      pages:   usize::from_str_radix(from, 16).ok()?..usize::from_str_radix(to, 16).ok()?,
      allowed: known.iter().filter(|(letter, _)| flags.contains(*letter)).map(|(_, flag)| flag).sum(),
   })
}

pub struct Writable {
   pages: Vec<(usize, c_int)>,
   size:  usize,
}

impl Writable {
   pub fn open(pages: &[usize], size: usize) -> Result<Self, Error> {
      let failed = |addr: usize| move |source: io::Error| Error::Protect { addr, source };
      let maps = fs::read_to_string("/proc/self/maps").map_err(failed(pages.first().copied().unwrap_or(0)))?;
      let maps: Vec<Mapping> = maps.lines().filter_map(mapping).collect();
      let mut known = Vec::with_capacity(pages.len());
      for &page in pages {
         let mapping = maps.iter().find(|mapping| mapping.pages.contains(&page));
         known.push((page, mapping.ok_or(Error::Unmapped { addr: page })?.allowed));
      }

      let mut open = Self { pages: Vec::with_capacity(pages.len()), size };
      for (page, allowed) in known {
         protect(page, size, allowed | libc::PROT_WRITE).map_err(failed(page))?;
         open.pages.push((page, allowed));
      }
      Ok(open)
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
   unsafe extern "C" {
      fn __clear_cache(from: usize, to: usize);
   }
   unsafe { __clear_cache(at, at + len) };
}

#[cfg(target_arch = "x86_64")]
pub const fn code_changed(_: usize, _: usize) {}

#[must_use]
pub fn read_memory(addr: usize, len: usize) -> Option<Vec<u8>> {
   let mut bytes: Vec<u8> = Vec::with_capacity(len);
   let to = libc::iovec { iov_base: bytes.as_mut_ptr().cast(), iov_len: len };
   let from = libc::iovec { iov_base: addr as *mut c_void, iov_len: len };
   let read = unsafe { libc::process_vm_readv(libc::getpid(), &raw const to, 1, &raw const from, 1, 0) };
   let read = usize::try_from(read).ok().filter(|read| *read > 0)?;
   unsafe { bytes.set_len(read) };
   Some(bytes)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_line_of_the_memory_map_tells_the_rights() {
      let line = "7f0010000000-7f0010002000 r-xp 00001000 08:01 42   /usr/lib/libc.so";
      let mapping = mapping(line).unwrap();
      assert_eq!((mapping.pages, mapping.allowed), (0x7F00_1000_0000..0x7F00_1000_2000, libc::PROT_READ | libc::PROT_EXEC));
   }
}
