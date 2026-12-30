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
      LazyMap,
   },
   os,
   redraw::{
      Target,
      redraw_somehow,
   },
   switches::Flag,
};

type NextFrame = unsafe extern "C" fn(*mut c_void, *mut c_void);

static NEXT_FRAME: OnceLock<NextFrame> = OnceLock::new();
static VALIDATION: AtomicUsize = AtomicUsize::new(0);

pub fn force_redraw() {
   os::force_redraw(VALIDATION.load(Ordering::Acquire));
}

pub fn redraw_overlays() {
   redraw_somehow(&[Target::Overlays]);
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

pub(super) fn find_next_frame(ix: &LazyMap<'_>) -> bool {
   match located::ANIMATION_FRAME.get(ix) {
      Ok(address) => {
         NEXT_FRAME.get_or_init(|| function_at(address));
         log::info!("windows: following frames at {address:#x}");
      },
      Err(err) => log::info!("windows: no animation frames ({err}), a timer does it"),
   }
   NEXT_FRAME.get().is_some()
}

#[cfg(windows)]
pub fn hook_redraw(ix: &LazyMap<'_>) {
   let found = located::get("gpui::window_validation", || {
      phoenix_sigs::locate::gpui::window_validation(ix)
   });
   match found {
      Ok(found) => {
         VALIDATION.store(found.disp, Ordering::Release);
         crate::os::FORCE_UPDATE_MESSAGE.store(found.message, Ordering::Release);
         log::info!("redraw: window check {found:x?}");
      },
      Err(err) => log::warn!("redraw: {err}, nothing can be redrawn on demand"),
   }
}
