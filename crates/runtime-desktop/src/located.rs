mod places;
mod saved;

use std::{
   fmt::Display,
   num::NonZero,
   ops::Deref,
   sync::{
      Mutex,
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   Found,
   index::{
      CodeMap,
      Isa,
   },
   locate,
};
pub use places::*;
pub use saved::{
   load,
   save,
};
use serde::{
   Serialize,
   de::DeserializeOwned,
};

use crate::switches::locked;

const SLOW: Duration = Duration::from_millis(300);

pub trait OrWarn<T> {
   fn or_warn(self, what: &str, without: &str) -> Option<T>;
}

impl<T, E: Display> OrWarn<T> for Result<T, E> {
   fn or_warn(self, what: &str, without: &str) -> Option<T> {
      self
         .inspect_err(|err| {
            let comma = if without.is_empty() { "" } else { ", " };
            log::warn!("{what}: {err}{comma}{without}");
         })
         .ok()
   }
}

pub struct LazyMap<'img> {
   image: &'img Image<'img>,
   index: OnceLock<CodeMap<'img>>,
}

impl<'img> LazyMap<'img> {
   pub const fn new(image: &'img Image<'img>) -> Self {
      Self {
         image,
         index: OnceLock::new(),
      }
   }

   #[cfg(target_arch = "x86_64")]
   pub fn hookable(&self, func: usize) -> Found<String> {
      let moved = locate::entry_bytes_to_move(self.image, func)?;
      Ok(format!("{func:#x}, moved by {moved} bytes"))
   }

   #[cfg(not(target_arch = "x86_64"))]
   pub fn hookable(&self, func: usize) -> Found<String> {
      let bounds = self.image.ends_of_function(func);
      let Some((_, end)) = bounds.filter(|&(start, _)| start == func) else {
         return locate::hookable(self, func);
      };
      locate::check_opening_for_hook(self.image, func, end)?;
      Ok(format!("{func:#x}"))
   }
}

impl<'img> Deref for LazyMap<'img> {
   type Target = CodeMap<'img>;

   fn deref(&self) -> &Self::Target {
      self.index.get_or_init(|| {
         let begun = Instant::now();
         let index = CodeMap::new(self.image, Isa::HOST);
         log::info!("places: read Discord's code in {:?}", begun.elapsed());
         index
      })
   }
}

pub struct Place<T> {
   name:      &'static str,
   early:     bool,
   find:      fn(&LazyMap<'_>) -> Found<T>,
   searching: Mutex<()>,
}

impl<T: Serialize + DeserializeOwned> Place<T> {
   const fn new(name: &'static str, early: bool, find: fn(&LazyMap<'_>) -> Found<T>) -> Self {
      Self {
         name,
         early,
         find,
         searching: Mutex::new(()),
      }
   }

   pub fn get(&self, ix: &LazyMap<'_>) -> Found<T> {
      let _only_once = locked(&self.searching);
      get(self.name, || (self.find)(ix))
   }
}

trait Search: Sync {
   fn is_due(&self) -> bool;
   fn run(&self, ix: &LazyMap<'_>);
}

impl<T: Serialize + DeserializeOwned> Search for Place<T> {
   fn is_due(&self) -> bool {
      self.early && !saved::has(self.name)
   }

   fn run(&self, ix: &LazyMap<'_>) {
      drop(self.get(ix));
   }
}

pub fn get<T: Serialize + DeserializeOwned>(
   name: &'static str,
   find: impl FnOnce() -> Found<T>,
) -> Found<T> {
   if let Some(found) = saved::known(name) {
      return found;
   }
   let begun = Instant::now();
   let found = find();
   let took = begun.elapsed();
   if took > SLOW {
      log::info!("locators: {name} took {took:?}");
   }
   saved::remember(name, &found);
   found
}

pub fn prefetch(ix: &LazyMap<'_>) {
   if !saved::is_open() {
      return;
   }
   let due: Vec<_> = ALL.iter().filter(|place| place.is_due()).collect();
   let next = AtomicUsize::new(0);
   let work = || {
      while let Some(place) = due.get(next.fetch_add(1, Ordering::Relaxed)) {
         place.run(ix);
      }
   };
   let cores = thread::available_parallelism().map_or(1, NonZero::get);
   thread::scope(|scope| {
      for _ in 0..cores.min(due.len()) {
         scope.spawn(work);
      }
   });
}

#[cfg(test)]
mod tests {
   use std::collections::BTreeSet;

   use super::*;

   #[test]
   fn no_two_places_share_a_name() {
      let names: BTreeSet<_> = NAMES.iter().collect();
      assert_eq!(names.len(), NAMES.len());
   }

   #[test]
   fn a_place_is_looked_for_once() {
      static LOOKED: AtomicUsize = AtomicUsize::new(0);
      let find = || {
         LOOKED.fetch_add(1, Ordering::Relaxed);
         Ok::<_, String>(7_usize)
      };
      saved::opened_for_a_test(|| {
         assert_eq!(get("test::once", find), Ok(7));
         assert_eq!(get("test::once", find), Ok(7));
      });
      assert_eq!(LOOKED.load(Ordering::Relaxed), 1);
   }

   #[test]
   fn what_was_not_found_is_kept_too() {
      saved::opened_for_a_test(|| {
         let missing = || Err::<usize, _>("nowhere".to_owned());
         assert_eq!(get("test::missing", missing), Err("nowhere".to_owned()));
         assert_eq!(get("test::missing", || Ok(1)), Err("nowhere".to_owned()));
      });
   }
}
