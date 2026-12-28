use std::{
   fs,
   path::{
      Path,
      PathBuf,
   },
   sync::Mutex,
   time::UNIX_EPOCH,
};

use phoenix_hook::image::{
   FunctionTable,
   Image,
};
use phoenix_runtime::located;
use phoenix_sigs::Found;
use serde::{
   Deserialize,
   Serialize,
   de::DeserializeOwned,
};
use serde_json::{
   Map,
   Value,
};

use crate::switches::locked;

const FILE: &str = "locators.json";

#[cfg(all(windows, x86_desktop))]
const SHIPPED: Option<&str> = Some(include_str!("../../located/windows-x86_64.json"));
#[cfg(not(all(windows, x86_desktop)))]
const SHIPPED: Option<&str> = None;

static OPEN: Mutex<Option<Notes>> = Mutex::new(None);

type Places = Map<String, Value>;

#[derive(Default, Serialize, Deserialize)]
struct List {
   key:     String,
   base:    u64,
   end:     u64,
   results: Places,
}

impl List {
   fn places_for(json: &[u8], key: &str, base: u64) -> Option<Places> {
      let list: Self = serde_json::from_slice(json).ok()?;
      if list.key != key {
         return None;
      }
      let mut places = list.results;
      if list.base != base {
         let moved = base.wrapping_sub(list.base);
         let change = |place| located::rebase(place, list.base..list.end, moved);
         places.values_mut().for_each(change);
      }
      Some(places)
   }
}

#[derive(Default)]
struct Notes {
   file:    PathBuf,
   list:    List,
   changed: bool,
   reused:  usize,
   found:   usize,
}

pub fn load(image: &Image<'_>, home: &Path) {
   let Some((base, end)) = located::span(image) else {
      return;
   };
   let build = build_of(image);
   let key = format!("{build}:{}", changed_at(&image.path));
   let file = home.join(FILE);
   let own = fs::read(&file).ok();
   let own = own.and_then(|json| List::places_for(&json, &key, base));
   let shipped = || {
      let places = List::places_for(SHIPPED?.as_bytes(), &build, base)?;
      log::info!(
         "locators: {} came with this version of Velacord",
         places.len()
      );
      Some(places)
   };
   let is_own = own.is_some();
   let results = own.or_else(shipped);
   let changed = !is_own && results.is_some();
   *locked(&OPEN) = Some(Notes {
      file,
      list: List {
         key,
         base,
         end,
         results: results.unwrap_or_default(),
      },
      changed,
      ..Notes::default()
   });
}

pub fn is_open() -> bool {
   locked(&OPEN).is_some()
}

pub fn has(name: &str) -> bool {
   let open = locked(&OPEN);
   open
      .as_ref()
      .is_some_and(|notes| notes.list.results.contains_key(name))
}

pub fn known<T: DeserializeOwned>(name: &str) -> Option<Found<T>> {
   let mut open = locked(&OPEN);
   let notes = open.as_mut()?;
   let found = Result::deserialize(notes.list.results.get(name)?).ok()?;
   notes.reused += 1;
   drop(open);
   Some(found)
}

pub fn remember<T: Serialize>(name: &str, found: &Found<T>) {
   let place = match serde_json::to_value(found) {
      Ok(place) => place,
      Err(err) => {
         log::warn!("locators: could not keep {name}: {err}");
         return;
      },
   };
   if let Some(notes) = locked(&OPEN).as_mut() {
      notes.list.results.insert(name.to_owned(), place);
      notes.changed = true;
      notes.found += 1;
   }
}

pub fn save() {
   let Some(notes) = locked(&OPEN).take() else {
      return;
   };
   log::info!(
      "locators: {} reused, {} found on this build",
      notes.reused,
      notes.found
   );
   if notes.changed
      && let Err(err) = located::save(&notes.file, &notes.list)
   {
      log::warn!("locators: could not save {}: {err}", notes.file.display());
   }
}

fn changed_at(file: &str) -> u128 {
   let changed = fs::metadata(file).and_then(|file| file.modified()).ok();
   let since = changed.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
   since.map_or(0, |since| since.as_nanos())
}

fn build_of(image: &Image<'_>) -> String {
   let size = fs::metadata(&image.path).map_or(0, |file| file.len());
   let marks = match (&image.build_id, &image.table) {
      (Some(id), _) => Some(id.as_bytes()),
      (None, FunctionTable::Pdata(functions)) => functions.bytes(image),
      (None, _) => None,
   };
   let mark = marks.map_or(0, fingerprint);
   format!("{}:{size}:{mark}", phoenix_sigs::SOURCE)
}

fn fingerprint(bytes: &[u8]) -> u64 {
   const START: u64 = 0xCBF2_9CE4_8422_2325;
   const STEP: u64 = 0x0100_0000_01B3;

   let mut mark = START;
   for &byte in bytes {
      mark = (mark ^ u64::from(byte)).wrapping_mul(STEP);
   }
   mark
}

#[cfg(test)]
pub fn opened_for_a_test(work: impl FnOnce()) {
   static ALONE: Mutex<()> = Mutex::new(());

   let _alone = locked(&ALONE);
   *locked(&OPEN) = Some(Notes::default());
   work();
   *locked(&OPEN) = None;
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   const WINDOWS: &str = include_str!("../../located/windows-x86_64.json");

   #[test]
   fn the_shipped_places_come_from_the_current_search_code() {
      let list: List = serde_json::from_str(WINDOWS).unwrap();
      let source = list.key.split(':').next();
      assert_eq!(
         source,
         Some(phoenix_sigs::SOURCE),
         "the search code changed, start Discord with this build and run scripts/ship-places.mjs"
      );
      assert!(
         list.results.len() > 150,
         "only {} places",
         list.results.len()
      );
   }

   #[test]
   fn a_list_only_counts_for_its_own_build() {
      let json = serde_json::to_vec(&json!({
         "key": "source:10:20",
         "base": 0x1_4000_0000_u64,
         "end": 0x1_5000_0000_u64,
         "results": { "a::b": { "Ok": [0x1_4000_1000_u64, 136] } },
      }))
      .unwrap();
      let places = |json: &[u8], key: &str, base| List::places_for(json, key, base);
      assert!(places(&json, "source:10:21", 0x1_4000_0000).is_none());
      assert!(places(b"{", "source:10:20", 0x1_4000_0000).is_none());
      let same = places(&json, "source:10:20", 0x1_4000_0000).unwrap();
      assert_eq!(same["a::b"], json!({ "Ok": [0x1_4000_1000_u64, 136] }));
      let moved = places(&json, "source:10:20", 0x7_0000_0000).unwrap();
      assert_eq!(moved["a::b"], json!({ "Ok": [0x7_0000_1000_u64, 136] }));
   }

   #[test]
   fn the_mark_of_a_build_stays_the_same() {
      assert_eq!(fingerprint(b""), 0xCBF2_9CE4_8422_2325);
      assert_eq!(fingerprint(b"a"), 0xAF63_DC4C_8601_EC8C);
   }

   #[test]
   fn places_are_counted_and_kept() {
      opened_for_a_test(|| {
         assert!(is_open() && !has("a"));
         assert_eq!(known::<usize>("a"), None);
         remember("a", &Ok(5_usize));
         assert!(has("a"));
         assert_eq!(known::<usize>("a"), Some(Ok(5)));
         assert_eq!(known::<String>("a"), None);
         let notes = locked(&OPEN);
         let notes = notes.as_ref().unwrap();
         assert_eq!((notes.found, notes.reused, notes.changed), (1, 1, true));
      });
   }
}
