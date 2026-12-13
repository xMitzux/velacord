use std::{
   ffi::c_void,
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::titlebar;

type RequestFn = unsafe extern "C" fn(*const c_void, u8);

const SERVER: u8 = 0;

static WAYLAND: OnceLock<RequestFn> = OnceLock::new();
static X11: OnceLock<RequestFn> = OnceLock::new();
static ON: AtomicBool = AtomicBool::new(false);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("titlebar::decorations", || titlebar::decorations(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("native titlebar: {err}, Discord keeps drawing its titlebar");
         return;
      },
   };
   for (target, detour, slot) in [
      (found.wayland, wayland as *const () as usize, &WAYLAND),
      (found.x11, x11 as *const () as usize, &X11),
   ] {
      if let Some(original) =
         unsafe { crate::hook::<RequestFn>(image, target, detour, "native titlebar") }
      {
         let _ = slot.set(original);
         log::info!("native titlebar: hooked @ {target:#x}");
      }
   }
}

pub fn ready() -> bool {
   WAYLAND.get().is_some() || X11.get().is_some()
}

pub fn enable(on: bool) {
   ON.store(on, Ordering::Release);
}

fn decorations(asked: u8) -> u8 {
   if ON.load(Ordering::Acquire) {
      SERVER
   } else {
      asked
   }
}

unsafe extern "C" fn wayland(window: *const c_void, asked: u8) {
   let original = *WAYLAND.wait();
   unsafe { original(window, decorations(asked)) }
}

unsafe extern "C" fn x11(window: *const c_void, asked: u8) {
   let original = *X11.wait();
   unsafe { original(window, decorations(asked)) }
}
