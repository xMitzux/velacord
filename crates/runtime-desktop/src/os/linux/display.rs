use std::{
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;

use crate::{
   detour::{
      Original,
      function_at,
      sret_wrap,
   },
   host::{
      Parts,
      WORD,
   },
   located::{
      self,
      LazyIndex,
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

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = match located::PRIMARY_DISPLAY.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop overlay: {err}");
         return;
      },
   };
   let Ok(all) = sret_wrap(found.displays) else {
      log::warn!("desktop overlay: no memory for a displays thunk");
      return;
   };
   ALL.get_or_init(|| function_at(all));
   let place = found.primary_display;
   if unsafe { PRIMARY.at_entry(image, place, on_primary, "desktop overlay") } {
      log::info!("desktop overlay: hooked primary_display @ {place:#x}");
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
      log::warn!("desktop overlay: displays() returned no readable Vec");
      return None;
   }
   log::info!(
      "desktop overlay: no primary display, using the first of {}",
      displays.len
   );
   Some(unsafe { start.read() })
}
