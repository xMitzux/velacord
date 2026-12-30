use std::{
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;

use crate::{
   detour::{
      Original,
      function_at,
      with_result_place,
   },
   host::{
      Parts,
      WORD,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
};

#[repr(C)]
#[derive(Clone, Copy)]
struct Display {
   counted: usize,
   methods: usize,
}

type Primary = unsafe extern "C" fn(*const u8) -> Display;
type All = unsafe extern "C" fn(*mut Parts, *const u8);

static PRIMARY: Original<Primary> = Original::new();
static ALL: OnceLock<All> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let Some(found) = located::PRIMARY_DISPLAY
      .get(ix)
      .or_warn("desktop overlay", "")
   else {
      return;
   };
   let Ok(all) = with_result_place(found.displays) else {
      log::warn!("overlay: the bridge for displays got no memory");
      return;
   };
   ALL.get_or_init(|| function_at(all));
   let place = found.primary_display;
   if unsafe { PRIMARY.at_entry(image, place, on_primary, "desktop overlay") } {
      log::info!("overlay: following primary_display at {place:#x}");
   }
}

unsafe extern "C" fn on_primary(platform: *const u8) -> Display {
   static INSTEAD: OnceLock<Option<Display>> = OnceLock::new();

   let primary = unsafe { (PRIMARY.function())(platform) };
   if primary.counted != 0 {
      return primary;
   }
   let instead = INSTEAD.get_or_init(|| unsafe { first(platform) });
   if let Some(display) = instead {
      let count = ptr::with_exposed_provenance_mut::<usize>(display.counted);
      unsafe { count.write(count.read() + 1) };
   }
   instead.unwrap_or(primary)
}

unsafe fn first(platform: *const u8) -> Option<Display> {
   let mut displays = Parts::empty(WORD);
   unsafe { (ALL.get()?)(&raw mut displays, platform) };
   let start = ptr::with_exposed_provenance::<Display>(displays.ptr);
   let is_a_list = displays.len <= displays.cap && !start.is_null() && start.is_aligned();
   if displays.len == 0 || !is_a_list {
      log::warn!("overlay: the list from displays() can't be read");
      return None;
   }
   log::info!(
      "overlay: nothing is marked as the main display, taking the first of {}",
      displays.len
   );
   Some(unsafe { start.read() })
}
