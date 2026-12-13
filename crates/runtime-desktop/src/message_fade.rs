use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::message_fade;

type InstantFn = unsafe extern "C" fn(*mut u8) -> bool;

static INSTANT: OnceLock<InstantFn> = OnceLock::new();
static READY: AtomicBool = AtomicBool::new(false);
static ON: AtomicBool = AtomicBool::new(false);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found =
      match crate::located::get("message_fade::message_fade", || message_fade::message_fade(ix)) {
         Ok(found) => found,
         Err(err) => {
            log::warn!("message fade: {err}");
            return;
         },
      };
   let detour = instant_detour as *const () as usize;
   let Some(orig) = (unsafe {
      crate::hook_call::<InstantFn>(image, found.arrival, detour, "message fade arrival")
   }) else {
      return;
   };
   let _ = INSTANT.set(orig);
   if unsafe {
      crate::hook_call::<InstantFn>(image, found.deletion, detour, "message fade deletion")
   }
   .is_some()
   {
      READY.store(true, Ordering::Release);
      log::info!(
         "message fade: hooked arrival @ {:#x} and deletion @ {:#x}",
         found.arrival,
         found.deletion
      );
   }
}

pub fn ready() -> bool {
   READY.load(Ordering::Acquire)
}

pub fn enable(on: bool) {
   ON.store(on, Ordering::Release);
}

extern "C" fn instant_detour(app: *mut u8) -> bool {
   if ON.load(Ordering::Acquire) {
      return true;
   }
   unsafe { INSTANT.wait()(app) }
}
