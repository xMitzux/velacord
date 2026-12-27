use std::{
   collections::BTreeMap,
   io::ErrorKind,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Arc,
      Condvar,
      Mutex,
      PoisonError,
      Weak,
   },
   time::{
      Duration,
      Instant,
   },
};

use serde_json::value::RawValue;

use crate::wasm::{
   Guest,
   Shared,
   bindings::velacord::plugin::storage::{
      FileError,
      Host,
      StorageError,
   },
   files,
   lock,
   session::{
      detach,
      exec,
   },
};

type Values = BTreeMap<String, Box<RawValue>>;

const KEPT_FOR: Duration = Duration::from_mins(5);

#[derive(Default)]
pub(crate) struct Stored {
   values:  Option<Values>,
   touched: Option<Instant>,
   watched: bool,
   unsaved: bool,
   saving:  bool,
   broken:  bool,
}

impl Stored {
   fn forget_if_quiet(&mut self) -> Option<Duration> {
      if self.unsaved || self.saving || self.broken {
         return Some(KEPT_FOR);
      }
      let quiet = self.touched.map_or(KEPT_FOR, |touched| touched.elapsed());
      let left = KEPT_FOR.checked_sub(quiet).filter(|left| !left.is_zero());
      if left.is_none() {
         self.values = None;
         self.watched = false;
      }
      left
   }
}

fn watch(stored: &Arc<Mutex<Stored>>, wait: Duration) -> bool {
   let Some(exec) = exec() else {
      return false;
   };
   let weak = Arc::downgrade(stored);
   exec.after(
      wait,
      Box::new(move || {
         if let Some(stored) = weak.upgrade() {
            let left = lock(&stored).forget_if_quiet();
            if left.is_some_and(|left| !watch(&stored, left)) {
               lock(&stored).watched = false;
            }
         }
      }),
   );
   true
}

pub(crate) fn stored(path: &Path) -> Arc<Mutex<Stored>> {
   static OPEN: Mutex<BTreeMap<PathBuf, Weak<Mutex<Stored>>>> = Mutex::new(BTreeMap::new());
   let mut open = lock(&OPEN);
   open.retain(|_, held| held.strong_count() > 0);
   open.get(path).and_then(Weak::upgrade).unwrap_or_else(|| {
      let fresh = Arc::<Mutex<Stored>>::default();
      open.insert(path.to_path_buf(), Arc::downgrade(&fresh));
      fresh
   })
}

static SAVES: Mutex<usize> = Mutex::new(0);
static SAVED: Condvar = Condvar::new();

pub(crate) fn wait_for_saves(most: Duration) {
   let running = lock(&SAVES);
   let waited = SAVED.wait_timeout_while(running, most, |running| *running != 0);
   drop(waited.unwrap_or_else(PoisonError::into_inner));
}

struct Save {
   plugin:   Arc<Shared>,
   finished: bool,
}

impl Save {
   fn begin(plugin: &Arc<Shared>) -> Self {
      *lock(&SAVES) += 1;
      Self {
         plugin:   Arc::clone(plugin),
         finished: false,
      }
   }

   fn next(&self) -> Option<serde_json::Result<Vec<u8>>> {
      let mut stored = lock(&self.plugin.stored);
      let unsaved = std::mem::take(&mut stored.unsaved);
      let text = stored
         .values
         .as_ref()
         .filter(|_| unsaved)
         .map(serde_json::to_vec);
      stored.saving = text.is_some();
      text
   }

   fn run(mut self) {
      while let Some(bytes) = self.next() {
         let saved = bytes
            .map_err(std::io::Error::from)
            .and_then(|bytes| crate::atomic_file::replace(&self.plugin.storage, &bytes));
         if let Err(err) = saved {
            self.plugin.storage_failed(&err);
            lock(&self.plugin.stored).broken = true;
         }
      }
      self.finished = true;
   }
}

impl Drop for Save {
   fn drop(&mut self) {
      if !self.finished {
         lock(&self.plugin.stored).saving = false;
      }
      *lock(&SAVES) -= 1;
      SAVED.notify_all();
   }
}

impl Shared {
   fn storage_failed(&self, what: &dyn std::fmt::Display) {
      log::error!("[{}] storage: {what}", self.name);
   }

   fn read_storage(&self) -> Result<Values, StorageError> {
      let bytes = match std::fs::read(&self.storage) {
         Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Values::new()),
         read => {
            read.map_err(|err| {
               self.storage_failed(&err);
               StorageError::Disk
            })?
         },
      };
      serde_json::from_slice(&bytes).map_err(|err| {
         log::error!("[{}] storage is not JSON: {err}", self.name);
         StorageError::BadJson
      })
   }

   fn values<R>(self: &Arc<Self>, with: impl FnOnce(&mut Values) -> R) -> Result<R, StorageError> {
      let mut stored = lock(&self.stored);
      if stored.values.is_none() {
         stored.values = Some(self.read_storage()?);
      }
      stored.touched = Some(Instant::now());
      stored.watched = stored.watched || watch(&self.stored, KEPT_FOR);
      Ok(with(stored.values.get_or_insert_default()))
   }

   fn save_soon(self: &Arc<Self>) -> Result<(), StorageError> {
      let mut stored = lock(&self.stored);
      stored.unsaved = true;
      let running = std::mem::replace(&mut stored.saving, true);
      let broken = std::mem::take(&mut stored.broken);
      drop(stored);
      if !running {
         let save = Save::begin(self);
         detach(move || save.run());
      }
      if broken {
         Err(StorageError::Disk)
      } else {
         Ok(())
      }
   }

   pub(crate) fn files(&self) -> PathBuf {
      files::dir_for(&self.storage)
   }
}

impl Host for Guest {
   fn get(&mut self, key: String) -> Option<String> {
      let value = self
         .plugin
         .values(|values| values.get(&key).map(|value| value.get().to_owned()));
      value.ok()?
   }

   fn set(&mut self, key: String, json: String) -> Result<(), StorageError> {
      let value = RawValue::from_string(json).map_err(|_| StorageError::BadJson)?;
      self
         .plugin
         .values(|values| drop(values.insert(key, value)))?;
      self.plugin.save_soon()
   }

   fn delete(&mut self, key: String) {
      let had_it = self.plugin.values(|values| values.remove(&key).is_some());
      if had_it.is_ok_and(|had_it| had_it)
         && let Err(err) = self.plugin.save_soon()
      {
         self.plugin.storage_failed(&format_args!("{err:?}"));
      }
   }

   fn keys(&mut self) -> Vec<String> {
      let keys = self
         .plugin
         .values(|values| values.keys().cloned().collect());
      keys.unwrap_or_default()
   }

   fn put_file(&mut self, name: String, bytes: Vec<u8>) -> Result<(), FileError> {
      files::put(&self.plugin.files(), &name, &bytes).map_err(|err| {
         match err {
            files::FileError::BadName => FileError::BadName,
            files::FileError::TooLarge => FileError::TooLarge,
            files::FileError::Full => FileError::Full,
            files::FileError::Disk => {
               self
                  .plugin
                  .storage_failed(&format_args!("could not write file {name}"));
               FileError::Disk
            },
         }
      })
   }

   fn get_file(&mut self, name: String) -> Option<Vec<u8>> {
      files::get(&self.plugin.files(), &name)
   }

   fn remove_file(&mut self, name: String) {
      if files::remove(&self.plugin.files(), &name) == Err(files::FileError::Disk) {
         self
            .plugin
            .storage_failed(&format_args!("could not remove file {name}"));
      }
   }

   fn list_files(&mut self) -> Vec<String> {
      files::list(&self.plugin.files())
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn untouched_for(quiet: Duration) -> Stored {
      Stored {
         values: Some(Values::new()),
         touched: Instant::now().checked_sub(quiet),
         watched: true,
         ..Stored::default()
      }
   }

   #[test]
   fn data_nobody_used_for_a_while_leaves_the_memory() {
      let mut busy = untouched_for(Duration::from_secs(60));
      let left = busy.forget_if_quiet().unwrap();
      assert!(left <= Duration::from_mins(4) && left > Duration::from_mins(3));
      assert!(busy.values.is_some() && busy.watched);
      let mut quiet = untouched_for(KEPT_FOR);
      assert!(quiet.forget_if_quiet().is_none());
      assert!(quiet.values.is_none() && !quiet.watched);
   }

   #[test]
   fn data_that_did_not_reach_the_disk_stays() {
      for state in 0..3 {
         let mut stored = Stored {
            unsaved: state == 0,
            saving: state == 1,
            broken: state == 2,
            ..untouched_for(KEPT_FOR * 2)
         };
         assert_eq!(stored.forget_if_quiet(), Some(KEPT_FOR));
         assert!(stored.values.is_some());
      }
   }

   #[test]
   fn the_same_file_is_only_open_once() {
      let one = stored(Path::new("test/storage-a.json"));
      assert!(Arc::ptr_eq(&one, &stored(Path::new("test/storage-a.json"))));
      assert!(!Arc::ptr_eq(
         &one,
         &stored(Path::new("test/storage-b.json"))
      ));
   }
}
