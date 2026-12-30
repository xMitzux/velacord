use std::{
   cell::Cell,
   ffi::c_void,
   panic::AssertUnwindSafe,
   ptr::{
      NonNull,
      null_mut,
   },
   sync::{
      Once,
      atomic::{
         AtomicBool,
         AtomicPtr,
         AtomicU32,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::Inline;

const PACING_THREAD: &str = "VSyncProvider";
const SLOWEST_DISPLAY: Duration = Duration::from_millis(17);
const NO_TICK: Duration = Duration::from_millis(1);

type Flush = unsafe extern "system" fn() -> i32;
type WaitForClock = unsafe extern "system" fn(u32, *const isize, u32) -> u32;

static IN_FRONT: AtomicU32 = AtomicU32::new(0);
static BEHIND: AtomicU32 = AtomicU32::new(0);
static INSTALL: Once = Once::new();
static READY: AtomicBool = AtomicBool::new(false);
static FLUSH: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WAIT_FOR_CLOCK: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

thread_local! {
   static PACES: Cell<Option<bool>> = const { Cell::new(None) };
   static DRAWN: Cell<Option<Instant>> = const { Cell::new(None) };
}

#[link(name = "kernel32")]
unsafe extern "system" {
   fn LoadLibraryW(name: *const u16) -> *mut u8;
   fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
   fn GetCurrentThread() -> isize;
   fn GetThreadDescription(thread: isize, name: *mut *mut u16) -> i32;
   fn LocalFree(memory: *mut c_void) -> *mut c_void;
}

pub fn follow_settings() -> bool {
   let config = crate::config::load();
   let front = u32::from(config.front_frames);
   let behind = if config.behind_frames == 0 {
      front
   } else {
      u32::from(config.behind_frames)
   };
   if front != 0 || behind != 0 {
      INSTALL.call_once(install);
      if !READY.load(Ordering::Acquire) {
         return false;
      }
   }
   let before = (
      IN_FRONT.swap(front, Ordering::AcqRel),
      BEHIND.swap(behind, Ordering::AcqRel),
   );
   if before != (front, behind) {
      log::info!("frame limit: {front} in front, {behind} behind other apps, 0 is no limit");
   }
   true
}

fn install() {
   let targets: [(&str, &std::ffi::CStr, *const (), &'static AtomicPtr<c_void>); 2] = [
      ("dwmapi.dll", c"DwmFlush", flush_detour as *const (), &FLUSH),
      (
         "dcomp.dll",
         c"DCompositionWaitForCompositorClock",
         wait_for_clock_detour as *const (),
         &WAIT_FOR_CLOCK,
      ),
   ];
   let mut hooked = 0;
   for (library, symbol, detour, slot) in targets {
      let name = symbol.to_string_lossy();
      let wide = library.encode_utf16().chain([0]).collect::<Vec<_>>();
      let module = unsafe { LoadLibraryW(wide.as_ptr()) };
      let target = if module.is_null() {
         None
      } else {
         NonNull::new(unsafe { GetProcAddress(module.cast(), symbol.as_ptr().cast()) })
      };
      let (Some(target), Some(detour)) = (target, NonNull::new(detour.cast_mut().cast())) else {
         log::info!("frame limit: this Windows has no {name}");
         continue;
      };
      match unsafe { Inline::attach_within(target, detour, slot) } {
         Ok(_) => hooked += 1,
         Err(err) => log::warn!("frame limit: can't follow {name}: {err}"),
      }
   }
   READY.store(hooked > 0, Ordering::Release);
   log::info!("frame limit: hooked {hooked} of 2 display waits");
}

fn paces_frames() -> bool {
   PACES.get().unwrap_or_else(|| {
      let paces = thread_name().is_some_and(|name| name == PACING_THREAD);
      PACES.set(Some(paces));
      paces
   })
}

fn thread_name() -> Option<String> {
   let mut name = null_mut::<u16>();
   if unsafe { GetThreadDescription(GetCurrentThread(), &raw mut name) } < 0 || name.is_null() {
      return None;
   }
   let len = (0..256)
      .take_while(|&at| unsafe { *name.add(at) } != 0)
      .count();
   let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(name, len) });
   unsafe { LocalFree(name.cast()) };
   Some(text)
}

fn too_early(since: Duration, frames: u32, refresh: Duration) -> bool {
   let Some(interval) = Duration::from_secs(1).checked_div(frames) else {
      return false;
   };
   since + refresh / 2 < interval
}

fn hold_back(refresh: Duration) -> bool {
   std::panic::catch_unwind(AssertUnwindSafe(|| {
      let (front, behind) = (
         IN_FRONT.load(Ordering::Acquire),
         BEHIND.load(Ordering::Acquire),
      );
      if front == 0 && behind == 0 || !paces_frames() {
         return false;
      }
      let frames = if front == behind || crate::system::window_focused() != Some(false) {
         front
      } else {
         behind
      };
      if DRAWN
         .get()
         .is_some_and(|drawn| too_early(drawn.elapsed(), frames, refresh))
      {
         return true;
      }
      DRAWN.set(Some(Instant::now()));
      false
   }))
   .unwrap_or(false)
}

fn paced<T: Copy>(wait: impl Fn() -> T, ticked: impl Fn(T) -> bool) -> T {
   loop {
      let began = Instant::now();
      let answer = wait();
      let refresh = began.elapsed();
      if !ticked(answer) || !hold_back(refresh.min(SLOWEST_DISPLAY)) {
         return answer;
      }
      if refresh < NO_TICK {
         std::thread::sleep(NO_TICK);
      }
   }
}

unsafe extern "system" fn flush_detour() -> i32 {
   let original = FLUSH.load(Ordering::Acquire);
   let original = unsafe { std::mem::transmute::<*mut c_void, Flush>(original) };
   paced(|| unsafe { original() }, |code| code >= 0)
}

unsafe extern "system" fn wait_for_clock_detour(
   count: u32,
   handles: *const isize,
   timeout: u32,
) -> u32 {
   let original = WAIT_FOR_CLOCK.load(Ordering::Acquire);
   let original = unsafe { std::mem::transmute::<*mut c_void, WaitForClock>(original) };
   paced(
      || unsafe { original(count, handles, timeout) },
      |answer| answer == count,
   )
}

#[cfg(test)]
mod tests {
   use super::*;

   fn drawn_in_ten_seconds(hertz: f64, frames: u32) -> u32 {
      let refresh = Duration::from_secs_f64(1.0 / hertz);
      let mut since = Duration::from_secs(1);
      let mut drawn = 0;
      let mut left = Duration::from_secs(10);
      while left > refresh {
         left -= refresh;
         since += refresh;
         if !too_early(since, frames, refresh) {
            since = Duration::ZERO;
            drawn += 1;
         }
      }
      drawn
   }

   #[test]
   fn stays_near_the_limit_on_every_display() {
      for hertz in [60.0, 75.0, 120.0, 143.0, 165.0, 240.0] {
         let drawn = drawn_in_ten_seconds(hertz, 30);
         assert!((240..=340).contains(&drawn), "{hertz} Hz drew {drawn}");
      }
   }

   #[test]
   fn a_limit_above_the_display_changes_nothing() {
      assert!(drawn_in_ten_seconds(60.0, 144) >= 598);
   }

   #[test]
   fn no_limit_never_holds_back() {
      assert!(!too_early(Duration::ZERO, 0, Duration::from_millis(7)));
   }
}
