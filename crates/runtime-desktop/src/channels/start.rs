use std::{
   cell::Cell,
   ffi::c_void,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::channel::StartSlot;

use super::{
   SetPart,
   fade,
};
use crate::detour::Original;

static SET_START: Original<SetPart> = Original::new();

thread_local! {
   static FADED: Cell<Option<(*mut c_void, usize)>> = const { Cell::new(None) };
}

pub fn install(image: &Image<'static>, start: Option<StartSlot>) {
   let Some(StartSlot { call: site, .. }) = start else {
      log::info!("desktop channels: no start slot, a faded channel keeps its icon bright");
      return;
   };
   let what = "desktop channels: start slot hook failed";
   if unsafe { SET_START.at_call(image, site, set_start, what) } {
      log::info!("desktop channels: hooked the start slot @ {site:#x}");
   }
}

pub fn fade_after(label: Option<(*mut c_void, Option<StartSlot>)>) {
   let start = label.and_then(|(item, start)| Some((item, start?.slot)));
   FADED.set(start);
}

unsafe extern "C" fn set_start(
   out: *mut c_void,
   item: *mut c_void,
   element: *mut c_void,
) -> *mut c_void {
   let faded = FADED.take().filter(|&(faded, _)| faded == out);
   let item = unsafe { SET_START.function()(out, item, element) };
   if let Some((_, slot)) = faded {
      unsafe { fade(item, slot, false) };
   }
   item
}
