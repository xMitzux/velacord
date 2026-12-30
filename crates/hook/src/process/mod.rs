#[cfg(target_os = "linux")] mod linux;
#[cfg(target_os = "macos")] mod macos;
#[cfg(target_os = "linux")] mod still;
#[cfg(unix)] mod unix;
#[cfg(windows)] mod windows;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

#[cfg(test)]
mod tests {
   use crate::image::Image;

   #[test]
   fn this_program_is_among_the_loaded_images() {
      let images = unsafe { Image::loaded() };
      let here = this_program_is_among_the_loaded_images as *const () as usize;
      let own = images.iter().find(|image| image.is_made_of_code(here)).unwrap();
      let running = std::env::current_exe().unwrap();
      assert_eq!(own.file_name(), running.file_name().unwrap());
      assert!(std::ptr::eq(own, &raw const images[0]), "the program itself comes first");
      if cfg!(not(target_os = "macos")) {
         assert_eq!(own.function_around(here), Some(here));
      }
      assert_eq!(images.iter().filter(|image| image.is_made_of_code(here)).count(), 1);
   }

   #[test]
   fn reading_memory_never_crashes() {
      let word = 0x1122_3344_u32;
      assert_eq!(super::copy_from_process((&raw const word).addr(), 4), Some(word.to_ne_bytes().to_vec()));
      assert_eq!(super::copy_from_process(0x10, 4), None);
   }
}
