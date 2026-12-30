use std::{
   collections::BTreeSet,
   path::PathBuf,
   sync::{
      Mutex,
      PoisonError,
   },
};

use phoenix_runtime::PluginFacts;

struct Seen {
   before:  BTreeSet<String>,
   written: BTreeSet<String>,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn file() -> Option<PathBuf> {
   Some(phoenix_runtime::state()?.home.join("seen-plugins.txt"))
}

fn read(path: &PathBuf) -> Option<BTreeSet<String>> {
   let text = std::fs::read_to_string(path).ok()?;
   Some(
      text
         .lines()
         .map(str::trim)
         .filter(|line| !line.is_empty())
         .map(str::to_owned)
         .collect(),
   )
}

#[must_use]
pub(crate) fn new_plugins(all: &[PluginFacts]) -> BTreeSet<String> {
   let Some(path) = file() else {
      return BTreeSet::new();
   };
   let now: BTreeSet<String> = all.iter().map(|plugin| plugin.name.clone()).collect();
   let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
   let seen = seen.get_or_insert_with(|| {
      read(&path).map_or_else(
         || {
            Seen {
               before:  now.clone(),
               written: BTreeSet::new(),
            }
         },
         |before| {
            Seen {
               written: before.clone(),
               before,
            }
         },
      )
   });
   let mut wanted = seen.written.clone();
   wanted.extend(now.iter().cloned());
   if wanted != seen.written {
      let text = wanted.iter().cloned().collect::<Vec<_>>().join("\n");
      if std::fs::write(&path, text).is_ok() {
         seen.written = wanted;
      }
   }
   now.difference(&seen.before).cloned().collect()
}
