use std::sync::OnceLock;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::media_viewer::PictureViewer;

use crate::{
   detour::Original,
   located::{
      AVATAR_VIEWER,
      LazyMap,
      OrWarn as _,
   },
   switches::Flag,
};

type ViewerCall = unsafe extern "C" fn(*mut u8, usize, usize, usize, usize) -> *mut u8;

static LAYOUT: OnceLock<PictureViewer> = OnceLock::new();
static VIEWER: Original<ViewerCall> = Original::new();
static CAN_SAVE: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = AVATAR_VIEWER.get(ix);
   let found = found.or_warn("avatar viewer", "pictures of people cannot be saved");
   let Some(layout) = found.map(|found| LAYOUT.get_or_init(|| found)) else {
      return;
   };
   if unsafe { VIEWER.at_builder(image, layout.build, viewer, "avatar viewer") } {
      log::info!("avatar viewer: hooked at {:#x}", layout.build);
   }
}

pub fn ready() -> bool {
   VIEWER.is_hooked()
}

pub fn unlock(on: bool) {
   CAN_SAVE.turn(on);
}

extern "C" fn viewer(
   out: *mut u8,
   url: usize,
   url_bytes: usize,
   animated: usize,
   options: usize,
) -> *mut u8 {
   let built = unsafe { VIEWER.function()(out, url, url_bytes, animated, options) };
   if CAN_SAVE.is_on()
      && !built.is_null()
      && let Some(layout) = LAYOUT.get()
   {
      unsafe { allow_saving(built, layout) };
   }
   built
}

unsafe fn allow_saving(viewer: *mut u8, layout: &PictureViewer) {
   unsafe {
      *viewer.offset(layout.without_menu) = 0;
      let first = viewer
         .offset(layout.items)
         .cast::<*mut u8>()
         .read_unaligned();
      if first.is_null() {
         return;
      }
      for option in [layout.copy, layout.save] {
         *first.offset(option) = 1;
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn layout() -> PictureViewer {
      PictureViewer {
         build:        0,
         items:        8,
         without_menu: 3,
         copy:         5,
         save:         6,
      }
   }

   #[test]
   fn saving_opens_the_menu_and_both_options() {
      let mut item = [0_u8; 8];
      let mut viewer = [9_u8; 16];
      viewer[8..].copy_from_slice(&(item.as_mut_ptr() as usize).to_le_bytes());
      unsafe { allow_saving(viewer.as_mut_ptr(), &layout()) };
      assert_eq!(viewer[..8], [9, 9, 9, 0, 9, 9, 9, 9]);
      assert_eq!(item, [0, 0, 0, 0, 0, 1, 1, 0]);
   }

   #[test]
   fn a_viewer_without_a_picture_is_left_alone() {
      let mut viewer = [0_u8; 16];
      unsafe { allow_saving(viewer.as_mut_ptr(), &layout()) };
      assert_eq!(viewer, [0; 16]);
   }
}
