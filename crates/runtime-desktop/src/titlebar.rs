use std::ffi::c_void;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::titlebar;

use crate::{
   detour::Original,
   located::{
      self,
      LazyMap,
      OrWarn,
   },
   switches::Flag,
};

type DecorateCall = unsafe extern "C" fn(*const c_void, u8);

const BY_THE_DESKTOP: u8 = 0;

static ON_WAYLAND: Original<DecorateCall> = Original::new();
static ON_X11: Original<DecorateCall> = Original::new();
static NATIVE: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let requests = located::get("titlebar::decorations", || titlebar::decorations(ix));
   let Some(requests) = requests.or_warn("native titlebar", "Discord draws its own") else {
      return;
   };
   let wayland =
      unsafe { ON_WAYLAND.at_entry(image, requests.wayland, wayland, "titlebar on Wayland") };
   let x11 = unsafe { ON_X11.at_entry(image, requests.x11, x11, "titlebar on X11") };
   log::info!("titlebar from the system: Wayland {wayland}, X11 {x11}");
}

pub fn ready() -> bool {
   [&ON_WAYLAND, &ON_X11]
      .iter()
      .any(|request| request.is_hooked())
}

pub fn enable(on: bool) {
   NATIVE.turn(on);
}

fn request(original: &Original<DecorateCall>, window: *const c_void, wanted: u8) {
   let who = if NATIVE.is_on() {
      BY_THE_DESKTOP
   } else {
      wanted
   };
   unsafe { original.function()(window, who) }
}

unsafe extern "C" fn wayland(window: *const c_void, wanted: u8) {
   request(&ON_WAYLAND, window, wanted);
}

unsafe extern "C" fn x11(window: *const c_void, wanted: u8) {
   request(&ON_X11, window, wanted);
}
