#[cfg(all(x86_desktop, any(windows, target_os = "linux")))]
pub use imp::{
   available,
   install,
   present_again,
   set_animating,
};

#[cfg(not(all(x86_desktop, any(windows, target_os = "linux"))))]
pub const fn install(_ix: &crate::located::LazyIndex<'_>) {}

#[cfg(not(all(x86_desktop, any(windows, target_os = "linux"))))]
pub const fn available() -> bool {
   false
}

#[cfg(not(all(x86_desktop, any(windows, target_os = "linux"))))]
pub const fn set_animating(_on: bool) -> bool {
   false
}

#[cfg(not(all(x86_desktop, any(windows, target_os = "linux"))))]
pub const fn present_again(_pace_with_display: bool) {}

#[cfg(all(x86_desktop, any(windows, target_os = "linux")))]
mod imp {
   use std::{
      cell::Cell,
      ffi::c_void,
      ptr::NonNull,
      sync::{
         Mutex,
         OnceLock,
         PoisonError,
         atomic::{
            AtomicBool,
            AtomicPtr,
            AtomicU8,
            Ordering,
         },
      },
      time::Duration,
   };
   #[cfg(windows)]
   use std::{
      sync::atomic::AtomicU64,
      time::Instant,
   };

   use phoenix_sigs::locate::frames::WindowFrames;

   use crate::os::{
      DesktopOs,
      Os,
   };

   static FOUND: OnceLock<WindowFrames> = OnceLock::new();
   static ANIMATING: AtomicBool = AtomicBool::new(false);
   static PUMPING: AtomicBool = AtomicBool::new(false);
   static DAMAGE_BEFORE: Mutex<Option<u8>> = Mutex::new(None);
   static PRESENT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

   const TICK: Duration = Duration::from_millis(16);
   #[cfg(windows)]
   const STALLED_MS: u64 = 100;
   #[cfg(windows)]
   const IDLE_MS: u64 = 2000;
   #[cfg(windows)]
   const IDLE_TICK: Duration = Duration::from_millis(250);
   #[cfg(windows)]
   static DRAWN_AT: AtomicU64 = AtomicU64::new(0);
   #[cfg(windows)]
   static EPOCH: OnceLock<Instant> = OnceLock::new();
   const RC_VALUE: usize = 2 * size_of::<usize>();

   type PresentFn = unsafe extern "C" fn(usize);

   thread_local! {
      static PRESENT_AGAIN: Cell<u8> = const { Cell::new(0) };
   }

   pub fn install(ix: &crate::located::LazyIndex<'_>) {
      match crate::located::WINDOW_FRAMES.get(ix) {
         Ok(found) => {
            let _ = FOUND.set(found);
         },
         Err(err) => log::warn!("window frames: disabled: {err}"),
      }
   }

   pub fn available() -> bool {
      FOUND.get().is_some()
   }

   pub fn set_animating(on: bool) -> bool {
      if !on {
         ANIMATING.store(false, Ordering::Release);
         sync_damage_tracking(false);
         return true;
      }
      if FOUND.get().is_none() || !hook_present() {
         return false;
      }
      ANIMATING.store(true, Ordering::Release);
      sync_damage_tracking(true);
      start_pump();
      true
   }

   pub fn present_again(pace_with_display: bool) {
      let want = if pace_with_display { 2 } else { 1 };
      PRESENT_AGAIN.set(PRESENT_AGAIN.get().max(want));
   }

   fn sync_damage_tracking(on: bool) {
      const OFF: u8 = 1;
      const VERIFY: u8 = 3;
      static TOLD: AtomicBool = AtomicBool::new(false);
      let Some(found) = FOUND.get() else {
         return;
      };
      if Os::read_memory(found.damage_switch, 1).is_none() {
         return;
      }
      let switch =
         unsafe { AtomicU8::from_ptr(std::ptr::with_exposed_provenance_mut(found.damage_switch)) };
      let mut before = DAMAGE_BEFORE.lock().unwrap_or_else(PoisonError::into_inner);
      if !on {
         if let Some(old) = before.take() {
            let _ = switch.compare_exchange(OFF, old, Ordering::Relaxed, Ordering::Relaxed);
         }
         return;
      }
      if before.is_some() {
         return;
      }
      let old = switch.load(Ordering::Relaxed);
      if old > VERIFY {
         if !TOLD.swap(true, Ordering::Relaxed) {
            log::warn!(
               "window frames: Phoenix's damage switch holds {old}, frames only move when Discord \
                redraws"
            );
         }
         return;
      }
      switch.store(OFF, Ordering::Relaxed);
      *before = Some(old);
   }

   fn hook_present() -> bool {
      static HOOKED: OnceLock<bool> = OnceLock::new();
      *HOOKED.get_or_init(|| {
         let Some(found) = FOUND.get() else {
            return false;
         };
         let target = NonNull::new(std::ptr::with_exposed_provenance_mut::<c_void>(
            found.present,
         ));
         let detour = NonNull::new((present_detour as *const ()).cast_mut().cast());
         let (Some(target), Some(detour)) = (target, detour) else {
            return false;
         };
         match unsafe { phoenix_hook::Inline::attach_into(target, detour, &PRESENT) } {
            Ok(_) => {
               log::info!(
                  "window frames: hooked Window::present @ {:#x}",
                  found.present
               );
               true
            },
            Err(err) => {
               log::warn!("window frames: hooking Window::present: {err}");
               false
            },
         }
      })
   }

   unsafe extern "C" fn present_detour(window: usize) {
      let entry = PRESENT.load(Ordering::Acquire);
      let orig = unsafe { std::mem::transmute::<*mut c_void, PresentFn>(entry) };
      let outer = PRESENT_AGAIN.replace(0);
      unsafe { orig(window) };
      let wanted = PRESENT_AGAIN.replace(outer);
      if wanted == 0 || !ANIMATING.load(Ordering::Acquire) {
         return;
      }
      let Some(found) = FOUND.get() else {
         return;
      };
      let Some(flag) = needs_present(window, found.needs_present) else {
         return;
      };
      unsafe { std::ptr::with_exposed_provenance_mut::<u8>(flag).write(1) };
      #[cfg(windows)]
      DRAWN_AT.store(now_ms(), Ordering::Relaxed);
      #[cfg(target_os = "linux")]
      if wanted >= 2 {
         Os::frame_again();
      }
   }

   fn needs_present(window: usize, offset: usize) -> Option<usize> {
      let word = |bytes: &[u8]| Some(usize::from_ne_bytes(bytes.try_into().ok()?));
      let slot = window.checked_add(offset)?;
      let rc = word(&Os::read_memory(slot, size_of::<usize>())?)?;
      if rc == 0 || !rc.is_multiple_of(align_of::<usize>()) {
         return None;
      }
      let rc_box = Os::read_memory(rc, RC_VALUE + 1)?;
      let (counts, value) = rc_box.split_at_checked(RC_VALUE)?;
      let (strong, weak) = counts.split_at_checked(size_of::<usize>())?;
      let held = word(strong)? > 0 && word(weak)? > 0;
      let at = rc.checked_add(RC_VALUE)?;
      (held && value.first().is_some_and(|&flag| flag <= 1)).then_some(at)
   }

   #[cfg(windows)]
   fn now_ms() -> u64 {
      u64::try_from(EPOCH.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
   }

   fn start_pump() {
      std::sync::atomic::fence(Ordering::SeqCst);
      if PUMPING.swap(true, Ordering::AcqRel) {
         return;
      }
      let spawned = std::thread::Builder::new()
         .name("velacord-window-frames".to_owned())
         .spawn(|| {
            loop {
               if !ANIMATING.load(Ordering::Acquire) {
                  PUMPING.store(false, Ordering::Release);
                  std::sync::atomic::fence(Ordering::SeqCst);
                  if !ANIMATING.load(Ordering::Acquire) || PUMPING.swap(true, Ordering::AcqRel) {
                     return;
                  }
               }
               #[cfg(windows)]
               let still = now_ms().saturating_sub(DRAWN_AT.load(Ordering::Relaxed));
               #[cfg(windows)]
               let (stalled, tick) = (
                  still >= STALLED_MS,
                  if still >= IDLE_MS { IDLE_TICK } else { TICK },
               );
               #[cfg(not(windows))]
               let (stalled, tick) = (true, TICK);
               if stalled {
                  Os::request_frames();
               }
               std::thread::sleep(tick);
            }
         });
      if let Err(err) = spawned {
         PUMPING.store(false, Ordering::Release);
         log::warn!("window frames: starting the frame thread: {err}");
      }
   }
}
