pub use platform::{
   available,
   install,
   present_again,
   set_animating,
};

#[cfg(not(all(x86_desktop, any(windows, target_os = "linux"))))]
mod platform {
   pub const fn install(_ix: &crate::located::LazyIndex<'_>) {}

   pub const fn available() -> bool {
      false
   }

   pub const fn set_animating(_on: bool) -> bool {
      false
   }

   pub const fn present_again(_pace_with_display: bool) {}
}

#[cfg(all(x86_desktop, any(windows, target_os = "linux")))]
mod platform {
   use std::{
      cell::Cell,
      ptr,
      sync::{
         LazyLock,
         Mutex,
         MutexGuard,
         OnceLock,
         atomic::{
            AtomicU8,
            Ordering,
         },
      },
      thread,
      time::{
         Duration,
         Instant,
      },
   };

   use phoenix_sigs::locate::frames::WindowFrames;

   use crate::{
      detour::Original,
      host::peek,
      located::{
         LazyIndex,
         WINDOW_FRAMES,
      },
      os,
      switches::{
         Flag,
         locked,
      },
   };

   type PresentFn = unsafe extern "C" fn(usize);

   #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
   enum Again {
      No,
      Soon,
      WithDisplay,
   }

   const FRAME: Duration = Duration::from_millis(16);
   const REST: Duration = Duration::from_millis(250);
   const STALLED: Duration = Duration::from_millis(if cfg!(windows) { 100 } else { 0 });
   const IDLE: Duration = if cfg!(windows) {
      Duration::from_secs(2)
   } else {
      Duration::MAX
   };

   static PLACES: OnceLock<WindowFrames> = OnceLock::new();
   static PRESENT: Original<PresentFn> = Original::new();
   static MOVING: Flag = Flag::off();
   static WARNED: Flag = Flag::off();
   static NUDGING: Mutex<bool> = Mutex::new(false);
   static DAMAGE: Damage = Damage(Mutex::new(None));

   thread_local! {
      static ASKED: Cell<Again> = const { Cell::new(Again::No) };
   }

   pub fn install(ix: &LazyIndex<'_>) {
      match WINDOW_FRAMES.get(ix) {
         Ok(places) => {
            PLACES.get_or_init(|| places);
         },
         Err(err) => log::warn!("window frames: {err}, animations stay still"),
      }
   }

   pub fn available() -> bool {
      PLACES.get().is_some()
   }

   pub fn set_animating(on: bool) -> bool {
      let ready = !on || PLACES.get().is_some_and(watch_presents);
      if ready {
         MOVING.turn(on);
         if let Some(switch) = PLACES.get().and_then(damage_switch) {
            DAMAGE.ignore(switch, on);
         }
         if on {
            keep_nudging();
         }
      }
      ready
   }

   pub fn present_again(pace_with_display: bool) {
      let asked = if pace_with_display {
         Again::WithDisplay
      } else {
         Again::Soon
      };
      ASKED.set(ASKED.get().max(asked));
   }

   fn watch_presents(places: &WindowFrames) -> bool {
      static HOOKED: OnceLock<bool> = OnceLock::new();
      *HOOKED.get_or_init(|| {
         phoenix_runtime::state().is_some_and(|state| unsafe {
            PRESENT.at_entry(
               &state.image,
               places.present,
               presented,
               "window frames, Window::present",
            )
         })
      })
   }

   struct Damage(Mutex<Option<u8>>);

   impl Damage {
      const IGNORED: u8 = 1;
      const LAST_MODE: u8 = 3;

      fn ignore(&self, switch: &AtomicU8, on: bool) {
         let mut own = locked(&self.0);
         if !on {
            if let Some(mode) = own.take()
               && let Err(newer) =
                  switch.compare_exchange(Self::IGNORED, mode, Ordering::Relaxed, Ordering::Relaxed)
            {
               log::debug!("window frames: the damage mode is {newer} by now");
            }
         } else if own.is_none() {
            let mode = switch.load(Ordering::Relaxed);
            if mode <= Self::LAST_MODE {
               switch.store(Self::IGNORED, Ordering::Relaxed);
               *own = Some(mode);
               drop(own);
            } else if WARNED.turn(true) {
               log::warn!("window frames: unknown damage mode {mode}, only redraws move frames");
            }
         }
      }
   }

   fn damage_switch(places: &WindowFrames) -> Option<&'static AtomicU8> {
      byte_at(places.damage_switch)?;
      let switch = ptr::with_exposed_provenance_mut(places.damage_switch);
      Some(unsafe { AtomicU8::from_ptr(switch) })
   }

   fn byte_at(address: usize) -> Option<u8> {
      os::read_memory(address, 1)?.first().copied()
   }

   fn shared_flag(window: usize, field: usize) -> Option<usize> {
      let [shared] = peek(window.checked_add(field)?)?;
      if shared == 0 || !shared.is_multiple_of(align_of::<usize>()) {
         return None;
      }
      let counts: [usize; 2] = peek(shared)?;
      let flag = shared.checked_add(size_of_val(&counts))?;
      let alive = !counts.contains(&0) && byte_at(flag)? <= 1;
      alive.then_some(flag)
   }

   unsafe extern "C" fn presented(window: usize) {
      let before = ASKED.replace(Again::No);
      unsafe { PRESENT.function()(window) };
      let asked = ASKED.replace(before);
      if asked == Again::No || !MOVING.is_on() {
         return;
      }
      let places = PLACES.wait();
      if let Some(flag) = shared_flag(window, places.needs_present) {
         unsafe { ptr::with_exposed_provenance_mut::<u8>(flag).write(1) };
         *drawn() = Instant::now();
         #[cfg(target_os = "linux")]
         if asked == Again::WithDisplay {
            os::frame_again();
         }
      }
   }

   fn keep_nudging() {
      let mut running = locked(&NUDGING);
      if *running {
         return;
      }
      let started = thread::Builder::new()
         .name("velacord-window-frames".to_owned())
         .spawn(|| {
            while still_moving() {
               thread::sleep(nudge());
            }
         });
      match started {
         Ok(_) => *running = true,
         Err(err) => log::warn!("window frames: no thread for the animation: {err}"),
      }
   }

   fn still_moving() -> bool {
      let mut running = locked(&NUDGING);
      *running = MOVING.is_on();
      *running
   }

   fn nudge() -> Duration {
      let still = drawn().elapsed();
      if still >= STALLED {
         os::request_frames();
      }
      if still >= IDLE { REST } else { FRAME }
   }

   fn drawn() -> MutexGuard<'static, Instant> {
      static AT: LazyLock<Mutex<Instant>> = LazyLock::new(|| Mutex::new(Instant::now()));
      locked(&AT)
   }

   #[cfg(test)]
   mod tests {
      use std::rc::Rc;

      use super::*;

      #[test]
      fn the_damage_mode_comes_back_unless_discord_changed_it() {
         let damage = Damage(Mutex::new(None));
         let switch = AtomicU8::new(2);
         damage.ignore(&switch, true);
         damage.ignore(&switch, true);
         assert_eq!(switch.load(Ordering::Relaxed), Damage::IGNORED);
         damage.ignore(&switch, false);
         assert_eq!(switch.load(Ordering::Relaxed), 2);
         damage.ignore(&switch, true);
         switch.store(3, Ordering::Relaxed);
         damage.ignore(&switch, false);
         assert_eq!(switch.load(Ordering::Relaxed), 3);
      }

      #[test]
      fn every_known_damage_mode_is_ignored() {
         for mode in [0, 2, Damage::LAST_MODE] {
            let damage = Damage(Mutex::new(None));
            let switch = AtomicU8::new(mode);
            damage.ignore(&switch, true);
            assert_eq!(switch.load(Ordering::Relaxed), Damage::IGNORED, "{mode}");
            damage.ignore(&switch, false);
            assert_eq!(switch.load(Ordering::Relaxed), mode);
         }
      }

      #[test]
      fn an_unknown_damage_mode_is_left_alone() {
         let damage = Damage(Mutex::new(None));
         let switch = AtomicU8::new(9);
         damage.ignore(&switch, true);
         assert_eq!(switch.load(Ordering::Relaxed), 9);
         damage.ignore(&switch, false);
         assert_eq!(switch.load(Ordering::Relaxed), 9);
      }

      #[test]
      fn only_a_living_flag_is_found() {
         let flag = Rc::new(Cell::new(true));
         let kept = Rc::downgrade(&flag);
         let value = Rc::as_ptr(&flag).addr();
         let window = [0, value - 2 * size_of::<usize>(), 0, 3];
         let at = window.as_ptr().addr();
         let word = size_of::<usize>();
         assert_eq!(shared_flag(at, word), Some(value));
         assert_eq!(shared_flag(at, 2 * word), None);
         assert_eq!(shared_flag(at, 3 * word), None);
         assert_eq!(shared_flag(usize::MAX, word), None);
         drop(flag);
         assert_eq!(shared_flag(at, word), None);
         drop(kept);
      }

      #[test]
      fn the_strongest_request_of_a_frame_wins() {
         present_again(true);
         present_again(false);
         assert!(ASKED.replace(Again::No) == Again::WithDisplay);
         present_again(false);
         assert!(ASKED.replace(Again::No) == Again::Soon);
      }
   }
}
