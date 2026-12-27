pub mod appearance;
mod basics;
mod bindings;
mod calls;
pub mod commands;
pub mod completions;
pub mod composer;
pub mod decorations;
pub mod endpoint;
pub mod entities;
pub mod events;
pub mod files;
mod host;
pub mod json;
mod libraries;
mod limits;
mod links;
pub mod lists;
pub mod media;
pub mod moves;
mod packed;
pub mod picks;
mod places;
pub mod recording;
pub mod regex;
pub mod requests;
mod seen;
pub mod sends;
pub mod session;
pub mod settings;
pub mod sharing;
mod storage;
mod stores;
pub mod system;
pub mod tabs;
pub mod tweaks;
pub mod ui;
pub mod voice;
mod web;

use std::{
   collections::BTreeMap,
   path::PathBuf,
   sync::{
      Arc,
      Mutex,
      MutexGuard,
      PoisonError,
      Weak,
      atomic::{
         AtomicU64,
         AtomicUsize,
         Ordering,
      },
   },
};

use bindings::velacord::plugin::settings::Spec;
pub(crate) use host::min_velacord;
pub use host::{
   Choices,
   Exports,
   Host,
   WasmError,
   choices,
   grants_of,
   host,
   start,
   version_of,
};
use limits::Limits;
pub use limits::MEMORY_CAP;
use session::{
   Budget,
   Io,
   Session,
};
use storage::Stored;
use tweaks::Held;
use wasmtime::component::ResourceTable;

use crate::{
   Chosen,
   IdKind,
   permissions::Permissions,
};

pub const OWNED: u64 = 1 << 63;

pub(crate) fn next_id() -> u64 {
   static GIVEN: AtomicU64 = AtomicU64::new(0);
   OWNED | (GIVEN.fetch_add(1, Ordering::Relaxed) + 1)
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
   mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Shared {
   name:        String,
   permissions: Arc<Permissions>,
   storage:     PathBuf,
   stored:      Arc<Mutex<Stored>>,
   specs:       Mutex<Vec<Spec>>,
   chosen:      Mutex<BTreeMap<String, Chosen>>,
   id_lists:    Mutex<BTreeMap<String, IdKind>>,
   answer:      Mutex<Option<(u16, Vec<u8>)>>,
   io:          Mutex<Io>,
   memory_peak: AtomicUsize,
}

impl Shared {
   fn new(
      name: &str,
      permissions: Permissions,
      chosen: BTreeMap<String, Chosen>,
      storage: PathBuf,
   ) -> Self {
      Self {
         name: name.to_owned(),
         permissions: Arc::new(permissions),
         stored: storage::stored(&storage),
         storage,
         specs: Mutex::default(),
         chosen: Mutex::new(chosen),
         id_lists: Mutex::default(),
         answer: Mutex::default(),
         io: Mutex::default(),
         memory_peak: AtomicUsize::new(0),
      }
   }

   #[cfg(test)]
   fn for_tests(name: &str) -> Self {
      let storage =
         std::env::temp_dir().join(format!("velacord-{name}-{}.json", std::process::id()));
      Self::new(name, Permissions::default(), BTreeMap::new(), storage)
   }
}

pub struct Guest {
   plugin:   Arc<Shared>,
   session:  Weak<Session>,
   exports:  Option<Arc<Exports>>,
   table:    ResourceTable,
   holds:    BTreeMap<String, Held>,
   refused:  Option<String>,
   blocking: bool,
   budget:   Budget,
   limits:   Limits,
}

impl Guest {
   fn new(plugin: &Arc<Shared>, session: &Arc<Session>) -> Self {
      Self {
         plugin:   Arc::clone(plugin),
         session:  Arc::downgrade(session),
         exports:  None,
         table:    ResourceTable::new(),
         holds:    BTreeMap::new(),
         refused:  None,
         blocking: false,
         budget:   Budget::default(),
         limits:   Limits::new(MEMORY_CAP),
      }
   }

   fn answers(&self, handler: impl Fn(&Exports) -> bool) -> bool {
      self.exports.as_deref().is_some_and(handler)
   }
}
