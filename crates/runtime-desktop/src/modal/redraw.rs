use std::{
   ffi::c_void,
   sync::{
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
   thread,
   time::Duration,
};

use super::stage;
use crate::{
   detour::function_at,
   located::{
      self,
      LazyIndex,
   },
   os,
   switches::Flag,
};

type NextFrame = unsafe extern "C" fn(*mut c_void, *mut c_void);

static NEXT_FRAME: OnceLock<NextFrame> = OnceLock::new();
static VALIDATION: AtomicUsize = AtomicUsize::new(0);

pub fn force_redraw() {
   os::force_redraw(VALIDATION.load(Ordering::Acquire));
}

pub fn refresh_overlays() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::Overlays]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   force_redraw();
}

pub unsafe fn request_animation_frame(window: *mut c_void, app: *mut c_void) -> bool {
   let next = NEXT_FRAME
      .get()
      .filter(|_| !window.is_null() && !app.is_null());
   if let Some(next) = next {
      unsafe { next(window, app) };
   }
   next.is_some()
}

pub(super) fn draw_next_frame(window: *mut c_void, app: *mut c_void) {
   const TICK: Duration = Duration::from_millis(16);
   static IS_TICKING: Flag = Flag::off();
   if unsafe { request_animation_frame(window, app) } || !IS_TICKING.turn(true) {
      return;
   }
   thread::spawn(|| {
      let mut goes_on = true;
      while goes_on {
         thread::sleep(TICK);
         goes_on = stage::is_moving();
         force_redraw();
      }
      IS_TICKING.turn(false);
   });
}

pub(super) fn find_next_frame(ix: &LazyIndex<'_>) -> bool {
   match located::ANIMATION_FRAME.get(ix) {
      Ok(address) => {
         NEXT_FRAME.get_or_init(|| function_at(address));
         log::info!("desktop modal: resolved animation_frame @ {address:#x}");
      },
      Err(err) => log::info!("desktop modal: animation_frame unavailable ({err}), using timer"),
   }
   NEXT_FRAME.get().is_some()
}

#[cfg(windows)]
pub fn install_redraw(ix: &LazyIndex<'_>) {
   let found = located::get("gpui::window_validation", || {
      phoenix_sigs::locate::gpui::window_validation(ix)
   });
   match found {
      Ok(found) => {
         VALIDATION.store(found.offset, Ordering::Release);
         crate::os::FORCE_UPDATE_MESSAGE.store(found.message, Ordering::Release);
         log::info!("desktop redraw: window validation {found:x?}");
      },
      Err(err) => log::warn!("desktop redraw: {err}, forced redraws do nothing"),
   }
}
