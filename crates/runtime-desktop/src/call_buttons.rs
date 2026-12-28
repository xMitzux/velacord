use std::ffi::c_void;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::calls;

use crate::{
   accessories::invalidate_discord_windows,
   detour::Original,
   located::{
      self,
      LazyIndex,
   },
   switches::Flag,
};

type ButtonsFn = unsafe extern "C" fn(*mut usize, *const c_void, u64) -> *mut usize;

const NO_BUTTON: usize = usize::MAX;

static VIDEO_AT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
static BUTTONS: Original<ButtonsFn> = Original::new();
static HIDDEN: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   match located::get("calls::call_buttons", || calls::call_buttons(ix)) {
      Ok(found) => {
         VIDEO_AT.get_or_init(|| found.video);
         unsafe { BUTTONS.at_builder(image, found.func, buttons, "call buttons") };
      },
      Err(err) => log::warn!("call buttons: {err}, they cannot be hidden"),
   }
}

pub fn ready() -> bool {
   BUTTONS.is_hooked()
}

pub fn hide(on: bool) {
   if HIDDEN.turn(on) {
      invalidate_discord_windows();
   }
}

unsafe extern "C" fn buttons(pair: *mut usize, client: *const c_void, channel: u64) -> *mut usize {
   match VIDEO_AT.get() {
      Some(&video) if HIDDEN.is_on() => {
         for offset in [0, video] {
            unsafe { pair.byte_add(offset).write(NO_BUTTON) };
         }
         pair
      },
      _ => unsafe { BUTTONS.function()(pair, client, channel) },
   }
}
