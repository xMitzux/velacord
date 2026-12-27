use std::{
   collections::BTreeMap,
   fs,
   io,
   sync::{
      Mutex,
      OnceLock,
   },
};

use serde::{
   Deserialize,
   Serialize,
};
use serde_json::Value;

use crate::{
   located,
   shared::held,
};

const FILE: &str = "native-locators.json";

#[derive(Default, Deserialize, Serialize)]
struct Places {
   stamp:   String,
   base:    u64,
   end:     u64,
   results: BTreeMap<String, Value>,
}

pub(super) struct Library {
   pub(super) owner:  String,
   pub(super) sha256: String,
}

impl Library {
   fn key(&self, name: &str) -> String {
      format!("{}/{}/{name}", self.owner, self.sha256)
   }
}

static PLACES: Mutex<Option<Places>> = Mutex::new(None);

impl Places {
   fn load() -> Option<Self> {
      let image = crate::target().ok()?;
      let stamp = located::stamp(&image.path)?;
      let (base, end) = located::span(&image)?;
      let saved = super::in_home(FILE).and_then(|file| fs::read(file).ok());
      let saved: Option<Self> = saved.and_then(|saved| serde_json::from_slice(&saved).ok());
      let mut places = saved
         .filter(|saved| saved.stamp == stamp)
         .unwrap_or_default();
      places.stamp = stamp;
      places.move_to(base, end);
      Some(places)
   }

   fn move_to(&mut self, base: u64, end: u64) {
      let moved = base.wrapping_sub(self.base);
      if moved != 0 {
         for place in self.results.values_mut() {
            located::rebase(place, self.base..self.end, moved);
         }
      }
      (self.base, self.end) = (base, end);
   }

   fn keep(&mut self, library: &Library, name: &str, value: Value) {
      let (owner, current) = (format!("{}/", library.owner), library.key(""));
      let is_outdated = |key: &str| key.starts_with(&owner) && !key.starts_with(&current);
      self.results.retain(|key, _| !is_outdated(key));
      self.results.insert(library.key(name), value);
   }
}

fn with<T>(run: impl FnOnce(&mut Places) -> Option<T>) -> Option<T> {
   let mut places = held(&PLACES);
   if places.is_none() {
      *places = Places::load();
   }
   places.as_mut().and_then(run)
}

pub(super) fn find(library: &Library, name: &str) -> Option<String> {
   with(|places| places.results.get(&library.key(name)).map(Value::to_string))
}

pub(super) fn keep(library: &Library, name: &str, value: Value) -> bool {
   let saved = with(|places| {
      places.keep(library, name, value);
      let file = super::in_home(FILE)?;
      Some(located::save(&file, places))
   });
   let warn = |error: &io::Error| log::warn!("[{}] saving {name}: {error}", library.owner);
   saved.is_some_and(|saved| saved.inspect_err(warn).is_ok())
}

pub(super) fn index() -> usize {
   static INDEX: OnceLock<usize> = OnceLock::new();

   *INDEX.get_or_init(|| {
      std::panic::catch_unwind(make_index).unwrap_or_else(|_| {
         log::error!("native: indexing the host's code panicked");
         0
      })
   })
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "arm"))]
fn make_index() -> usize {
   use phoenix_sigs::index::{
      Index,
      Isa,
   };

   let image = match crate::target() {
      Ok(image) => Box::leak(Box::new(image)),
      Err(error) => {
         log::error!("native: no image to index: {error}");
         return 0;
      },
   };
   let start = std::time::Instant::now();
   let index = Box::leak(Box::new(Index::new(image, Isa::HOST)));
   let shared = Box::leak(Box::new(index.share()));
   let took = start.elapsed();
   log::info!(
      "native: indexed {} for native libraries in {took:?}",
      image.path
   );
   std::ptr::from_ref(shared.parts()).expose_provenance()
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "arm")))]
const fn make_index() -> usize {
   0
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   #[test]
   fn only_places_of_the_newest_library_are_kept_and_they_move_with_discord() {
      let library = |owner: &str, sha256: &str| {
         Library {
            owner:  owner.to_owned(),
            sha256: sha256.to_owned(),
         }
      };
      let (old, new, other) = (library("a", "1"), library("a", "2"), library("ab", "1"));
      let mut places = Places::default();
      places.move_to(0x1000, 0x2000);
      places.keep(&old, "x", json!(0x1100));
      places.keep(&other, "x", json!({ "at": 0x1200, "size": 8 }));
      places.keep(&new, "y", json!([0x1FFF, 0x2000]));
      assert_eq!(Vec::from_iter(places.results.keys()), ["a/2/y", "ab/1/x"]);
      places.move_to(0x5000, 0x6000);
      assert_eq!(places.results["a/2/y"], json!([0x5FFF, 0x2000]));
      assert_eq!(places.results["ab/1/x"], json!({ "at": 0x5200, "size": 8 }));
      places.keep(&new, "y", json!(1));
      assert_eq!(places.results["a/2/y"], json!(1));
   }
}
