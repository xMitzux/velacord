use std::sync::{
   Mutex,
   MutexGuard,
   OnceLock,
   PoisonError,
   atomic::{
      AtomicBool,
      AtomicU32,
      Ordering,
   },
};

use phoenix_sigs::{
   Found,
   locate::{
      CodePatch,
      apply_all,
      composer::composer_gift,
      forward,
      profile_roles,
      spotify,
      user_link,
   },
};

use crate::located::{
   self,
   LazyIndex,
};

pub fn locked<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
   shared.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Flag(AtomicBool);

impl Flag {
   pub const fn off() -> Self {
      Self(AtomicBool::new(false))
   }

   pub fn is_on(&self) -> bool {
      self.0.load(Ordering::Acquire)
   }

   pub fn turn(&self, on: bool) -> bool {
      self.0.swap(on, Ordering::AcqRel) != on
   }
}

pub struct Number(AtomicU32);

impl Number {
   pub const fn new(value: f32) -> Self {
      Self(AtomicU32::new(value.to_bits()))
   }

   pub fn get(&self) -> f32 {
      f32::from_bits(self.0.load(Ordering::Acquire))
   }

   pub fn set(&self, value: f32) -> bool {
      self.0.swap(value.to_bits(), Ordering::AcqRel) != value.to_bits()
   }
}

pub struct Users(Mutex<usize>);

impl Users {
   pub const fn none() -> Self {
      Self(Mutex::new(0))
   }

   pub fn join(&self, start: impl FnOnce() -> bool) -> bool {
      let mut count = locked(&self.0);
      let running = *count > 0 || start();
      *count += usize::from(running);
      running
   }

   pub fn leave(&self, stop: impl FnOnce()) {
      let mut count = locked(&self.0);
      if *count == 1 {
         stop();
      }
      *count = count.saturating_sub(1);
   }
}

pub struct CodeSwitch {
   what:   &'static str,
   places: OnceLock<Vec<CodePatch>>,
   users:  Users,
}

impl CodeSwitch {
   pub const fn new(what: &'static str) -> Self {
      Self {
         what,
         places: OnceLock::new(),
         users: Users::none(),
      }
   }

   pub fn found(&self, places: Found<Vec<CodePatch>>, without: &str) {
      match places {
         Ok(places) => {
            self.places.get_or_init(|| places);
         },
         Err(err) => log::warn!("{}: {err}, {without}", self.what),
      }
   }

   pub fn join(&self) -> bool {
      self.users.join(|| self.write(true))
   }

   pub fn leave(&self) {
      self.users.leave(|| {
         self.write(false);
      });
   }

   fn write(&self, on: bool) -> bool {
      let (Some(places), Some(state)) = (self.places.get(), phoenix_runtime::state()) else {
         return false;
      };
      match unsafe { apply_all(&state.image, places, on) } {
         Ok(()) => true,
         Err(err) => {
            log::error!("{}: {err}", self.what);
            false
         },
      }
   }
}

pub static STAY_AFTER_FORWARD: CodeSwitch = CodeSwitch::new("stay after forward");
pub static UNLOADED_USERS: CodeSwitch = CodeSwitch::new("unloaded users");
pub static ALL_ROLES: CodeSwitch = CodeSwitch::new("profile roles");
pub static NO_GIFT_BUTTON: CodeSwitch = CodeSwitch::new("composer gift");
static MUSIC_IN_CALLS: CodeSwitch = CodeSwitch::new("spotify in calls");
static MUSIC_WHILE_IDLE: CodeSwitch = CodeSwitch::new("spotify while idle");

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Music {
   InCalls,
   WhileIdle,
}

impl Music {
   pub const fn switch(self) -> &'static CodeSwitch {
      match self {
         Self::InCalls => &MUSIC_IN_CALLS,
         Self::WhileIdle => &MUSIC_WHILE_IDLE,
      }
   }
}

fn one(place: CodePatch) -> Vec<CodePatch> {
   vec![place]
}

pub fn find_forward(ix: &LazyIndex<'_>) {
   let place = located::get("forward::stay_after_forward", || {
      forward::stay_after_forward(ix)
   });
   STAY_AFTER_FORWARD.found(place.map(one), "a forward still opens its channel");
}

pub fn find_unloaded_users(ix: &LazyIndex<'_>) {
   let place = located::get("user_link::open_unloaded_users", || {
      user_link::open_unloaded_users(ix)
   });
   UNLOADED_USERS.found(place.map(one), "mentions of unknown people stay plain text");
}

pub fn find_gift(ix: &LazyIndex<'_>) {
   let place = located::get("composer::composer_gift", || composer_gift(ix));
   NO_GIFT_BUTTON.found(place.map(one), "the gift button stays");
}

pub fn find_roles(ix: &LazyIndex<'_>) {
   let places = located::get("profile_roles::expand_roles", || {
      profile_roles::expand_roles(ix)
   });
   ALL_ROLES.found(places, "profiles keep their short role list");
}

pub fn find_spotify(ix: &LazyIndex<'_>) {
   let pause = located::get("spotify::auto_pause", || spotify::auto_pause(ix));
   MUSIC_IN_CALLS.found(pause.map(one), "Discord keeps pausing the music");
   let idle = located::get("spotify::idle_activity", || spotify::idle_activity(ix));
   MUSIC_WHILE_IDLE.found(idle.map(one), "the song leaves the profile while idle");
}

#[cfg(test)]
mod tests {
   use std::cell::Cell;

   use super::*;

   #[test]
   fn a_flag_tells_whether_it_changed() {
      let flag = Flag::off();
      assert!(flag.turn(true));
      assert!(!flag.turn(true));
      assert!(flag.is_on());
      assert!(flag.turn(false));
   }

   #[test]
   fn a_new_number_is_noticed_once() {
      let number = Number::new(1.0);
      assert!(number.set(2.5));
      assert!(!number.set(2.5));
      assert!((number.get() - 2.5).abs() < f32::EPSILON);
   }

   #[test]
   fn only_the_first_starts_and_only_the_last_stops() {
      let users = Users::none();
      let (starts, stops) = (Cell::new(0), Cell::new(0));
      let start = || {
         starts.set(starts.get() + 1);
         true
      };
      let stop = || stops.set(stops.get() + 1);
      assert!(users.join(start));
      assert!(users.join(start));
      users.leave(stop);
      assert_eq!((starts.get(), stops.get()), (1, 0));
      users.leave(stop);
      users.leave(stop);
      assert_eq!((starts.get(), stops.get()), (1, 1));
   }

   #[test]
   fn a_failed_start_counts_nobody() {
      let users = Users::none();
      assert!(!users.join(|| false));
      let stopped = Cell::new(false);
      users.leave(|| stopped.set(true));
      assert!(!stopped.get());
      assert!(users.join(|| true));
   }

   #[test]
   fn a_switch_without_a_place_refuses() {
      let switch = CodeSwitch::new("test");
      assert!(!switch.join());
      switch.leave();
   }
}
