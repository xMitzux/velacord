#[cfg(not(arm64_desktop))] use std::ffi::c_void;
use std::sync::OnceLock;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::message::{
   self,
   BodyOfMessage,
};

use super::known;
use crate::{
   detour::Original,
   host::nth_word,
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
};

#[cfg(not(arm64_desktop))]
type Built = *mut c_void;

#[cfg(arm64_desktop)]
#[repr(C)]
struct Built(usize, usize);

type Build =
   unsafe extern "C" fn(*const u8, *mut u8, usize, usize, usize, usize, usize, usize) -> Built;

static BUILD: Original<Build> = Original::new();
static BODY: OnceLock<BodyOfMessage> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>, row: usize) {
   const WHAT: &str = "rows: can't follow how message text is drawn";

   let found = located::get("message::body_of_message", || {
      message::body_of_message(ix, row)
   });
   let Some(body) = found.or_warn("desktop accessories", "message text keeps its color") else {
      return;
   };
   let body = BODY.get_or_init(|| body);
   if unsafe { BUILD.at_entry(image, body.build, build, WHAT) } {
      log::info!(
         "rows: following message text at {:#x} (message id +{:#x}, colors +{:#x})",
         body.build,
         body.id,
         body.colors
      );
   }
}

unsafe extern "C" fn build(
   message: *const u8,
   config: *mut u8,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
) -> Built {
   let original = || unsafe { BUILD.function()(message, config, a2, a3, a4, a5, a6, a7) };
   if message.is_null() || !known::active() {
      return original();
   }
   let body = BODY.wait();
   let id = unsafe { nth_word(message, body.id) } as u64;
   let built = match known::text_tint(id) {
      Some(color) if !config.is_null() => {
         let place = unsafe { config.add(body.colors) };
         unsafe { with_word(place, |theme| color.over(theme), original) }
      },
      _ => original(),
   };
   #[cfg(x86_desktop)]
   if !built.is_null() && crate::above::ready() && known::has_lines_above(id) {
      return unsafe { crate::above::put(built, id) };
   }
   built
}

unsafe fn with_word<T>(
   place: *mut u8,
   change: impl FnOnce(u32) -> u32,
   work: impl FnOnce() -> T,
) -> T {
   let place = place.cast::<[u8; 4]>();
   let before = unsafe { place.read() };
   let changed = change(u32::from_ne_bytes(before));
   unsafe { place.write(changed.to_ne_bytes()) };
   let done = work();
   unsafe { place.write(before) };
   done
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_word_is_only_changed_while_the_work_runs() {
      let mut words = [1_u32, 2, 3];
      let place = (&raw mut words[1]).cast::<u8>();
      let seen = unsafe { with_word(place, |word| word + 10, || place.cast::<u32>().read()) };
      assert_eq!(seen, 12);
      assert_eq!(words, [1, 2, 3]);
   }
}
