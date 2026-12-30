use std::{
   cell::Cell,
   ffi::c_void,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::channel::SlotAtStart;

use super::{
   SetPart,
   fade,
};
use crate::detour::Original;

static SET_START: Original<SetPart> = Original::new();

thread_local! {
   static FADED: Cell<Option<(*mut c_void, usize)>> = const { Cell::new(None) };
}

pub fn install(image: &Image<'static>, start: Option<SlotAtStart>) {
   let Some(SlotAtStart { call: site, .. }) = start else {
      log::info!("desktop channels: no start slot, a faded channel keeps its icon bright");
      return;
   };
   let what = "channel list: can't follow the space before a name";
   if unsafe { SET_START.at_call(image, site, set_start, what) } {
      log::info!("channel list: following the space before a name at {site:#x}");
   }
}

pub fn fade_after(label: Option<(*mut c_void, Option<SlotAtStart>)>) {
   let start = label.and_then(|(item, start)| Some((item, start?.slot)));
   FADED.set(start);
}

unsafe extern "C" fn set_start(
   made: *mut c_void,
   row: *mut c_void,
   icon: *mut c_void,
) -> *mut c_void {
   let faded = FADED.take().filter(|&(faded, _)| faded == made);
   let item = unsafe { SET_START.function()(made, row, icon) };
   if let Some((_, slot)) = faded {
      unsafe { fade(item, slot, false) };
   }
   item
}
