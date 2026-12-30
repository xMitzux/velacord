use std::ffi::c_void;

use libc::c_int;

use crate::image::Image;

pub fn image_at(addr: usize) -> Option<Image<'static>> {
   let images = unsafe { Image::loaded() };
   images.into_iter().find(|image| image.is_made_of_code(addr))
}

pub fn page_size() -> usize {
   const USUAL: usize = 0x4000;
   usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(USUAL)
}

pub fn runnable(near: Option<usize>, len: usize) -> Option<usize> {
   const ALLOWED: c_int = libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC;
   #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
   const KIND: c_int = libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT;
   #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
   const KIND: c_int = libc::MAP_PRIVATE | libc::MAP_ANON;

   let hint = near.unwrap_or(0) as *mut c_void;
   let block = unsafe { libc::mmap(hint, len, ALLOWED, KIND, -1, 0) };
   (block != libc::MAP_FAILED).then(|| block.addr())
}

#[cfg(x86_desktop)]
pub fn return_it(block: usize, len: usize) {
   unsafe { libc::munmap(block as *mut c_void, len) };
}
