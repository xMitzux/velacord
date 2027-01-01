mod app;
mod bindings;
mod calls;
pub mod commands;
mod completions;
pub mod composer;
pub mod data;
pub mod desktop;
pub mod events;
pub mod files;
pub mod glass;
mod host;
mod limits;
mod links;
pub mod lists;
pub mod lock_screen;
pub mod looks;
pub mod marks;
pub mod media;
pub mod moves;
pub mod options;
mod packed;
mod past;
pub mod pattern;
mod places;
mod recording;
pub mod rest;
mod seen;
pub mod session;
mod sharing;
mod storage;
pub mod tabs;
mod trouble;
pub mod tweaks;
pub mod ui;
mod voice;
mod web;
pub mod wire;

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
   time::{
      Duration,
      Instant,
   },
};

use bindings::velacord::api::options::OptionRow;
use data::Shapes;
pub use host::{
   Choices,
   Exports,
   Host,
   WasmError,
   choices,
   host,
   rights_in,
   start,
   version_in,
};
pub(crate) use host::{
   min_velacord,
   starts,
};
use limits::Limits;
pub use limits::MEMORY_CAP;
use session::{
   Budget,
   Io,
   Session,
};
use storage::Stored;
use tweaks::Kept;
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
   specs:       Mutex<Vec<OptionRow>>,
   chosen:      Mutex<BTreeMap<String, Chosen>>,
   id_lists:    Mutex<BTreeMap<String, IdKind>>,
   answer:      Mutex<Option<(u16, Vec<u8>)>>,
   io:          Mutex<Io>,
   memory_peak: AtomicUsize,
   returned:    Mutex<Option<Instant>>,
}

impl Shared {
   const SETTLING: Duration = Duration::from_secs(10);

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
         returned: Mutex::new(Some(Instant::now())),
      }
   }

   fn starts(&self, by_hand: bool) {
      *lock(&self.returned) = (!by_hand).then(Instant::now);
   }

   fn is_returning(&self) -> bool {
      lock(&self.returned).is_some_and(|since| since.elapsed() < Self::SETTLING)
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
   holds:    BTreeMap<String, Kept>,
   shapes:   Shapes,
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
         shapes:   Shapes::default(),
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
