use std::{
   cell::Cell,
   sync::{
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU8,
         AtomicU32,
         AtomicU64,
         Ordering,
      },
   },
   thread::LocalKey,
};

use phoenix_sigs::{
   Found,
   locate::{
      PatchOfCode,
      apply_patches,
      composer::gift_button,
      forward,
      link_to_person,
      roles_in_profile,
      spotify,
   },
};

use crate::located::{
   self,
   LazyMap,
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

pub struct Chosen(AtomicU8);

impl Chosen {
   pub const fn none() -> Self {
      Self(AtomicU8::new(0))
   }

   pub fn choose(&self, bits: impl Iterator<Item = u8>) -> bool {
      let chosen = bits.fold(0, |all, bit| all | bit);
      self.0.swap(chosen, Ordering::AcqRel) != chosen
   }

   pub fn is_empty(&self) -> bool {
      self.0.load(Ordering::Acquire) == 0
   }

   pub fn has(&self, bit: u8) -> bool {
      self.0.load(Ordering::Acquire) & bit != 0
   }
}

pub struct ForNow<T: Copy + 'static>(&'static LocalKey<Cell<T>>, T);

impl<T: Copy> ForNow<T> {
   pub fn set(place: &'static LocalKey<Cell<T>>, value: T) -> Self {
      Self(place, place.replace(value))
   }
}

impl<T: Copy> Drop for ForNow<T> {
   fn drop(&mut self) {
      self.0.set(self.1);
   }
}

pub struct Counter(AtomicU64);

impl Counter {
   pub const fn from(start: u64) -> Self {
      Self(AtomicU64::new(start))
   }

   pub fn now(&self) -> u64 {
      self.0.load(Ordering::Acquire)
   }

   pub fn step(&self) {
      self.0.fetch_add(1, Ordering::AcqRel);
   }
}

pub trait Owned {
   fn id(&self) -> u64;
}

pub struct Added<T> {
   items: Mutex<Vec<T>>,
   some:  Flag,
}

impl<T: Owned> Added<T> {
   pub const fn none() -> Self {
      Self {
         items: Mutex::new(Vec::new()),
         some:  Flag::off(),
      }
   }

   pub fn is_empty(&self) -> bool {
      !self.some.is_on()
   }

   pub fn items(&self) -> MutexGuard<'_, Vec<T>> {
      locked(&self.items)
   }

   pub fn put(&self, item: T, fit: impl FnOnce(&[T]) -> bool) -> bool {
      let mut items = self.items();
      items.push(item);
      let fit = fit(&items);
      if !fit {
         items.pop();
      }
      self.some.turn(!items.is_empty());
      fit
   }

   pub fn remove(&self, id: u64) {
      let mut items = self.items();
      items.retain(|item| item.id() != id);
      self.some.turn(!items.is_empty());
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
   places: OnceLock<Vec<PatchOfCode>>,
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

   pub fn found(&self, places: Found<Vec<PatchOfCode>>, without: &str) {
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
      match unsafe { apply_patches(&state.image, places, on) } {
         Ok(()) => true,
         Err(err) => {
            log::error!("{}: {err}", self.what);
            false
         },
      }
   }
}

pub static KEEP_PLACE: CodeSwitch = CodeSwitch::new("staying put after forwarding");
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

fn one(place: PatchOfCode) -> Vec<PatchOfCode> {
   vec![place]
}

pub fn find_forward(ix: &LazyMap<'_>) {
   let place = located::get("forward::keep_place", || forward::keep_place(ix));
   KEEP_PLACE.found(place.map(one), "a forward still opens its channel");
}

pub fn find_unloaded_users(ix: &LazyMap<'_>) {
   let place = located::get("link_to_person::opens_unknown_people", || {
      link_to_person::opens_unknown_people(ix)
   });
   UNLOADED_USERS.found(place.map(one), "mentions of unknown people stay plain text");
}

pub fn find_gift(ix: &LazyMap<'_>) {
   let place = located::get("composer::gift_button", || gift_button(ix));
   NO_GIFT_BUTTON.found(place.map(one), "the gift button can't be hidden");
}

pub fn find_roles(ix: &LazyMap<'_>) {
   let places = located::get("roles_in_profile::shows_all_roles", || {
      roles_in_profile::shows_all_roles(ix)
   });
   ALL_ROLES.found(places, "profiles keep their short role list");
}

pub fn find_spotify(ix: &LazyMap<'_>) {
   let pause = located::get("spotify::pauses_by_itself", || {
      spotify::pauses_by_itself(ix)
   });
   MUSIC_IN_CALLS.found(pause.map(one), "Discord keeps pausing the music");
   let idle = located::get("spotify::activity_when_idle", || {
      spotify::activity_when_idle(ix)
   });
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
