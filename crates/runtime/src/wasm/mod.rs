pub mod actions;
pub mod appearance;
pub mod completions;
mod bindings;
pub mod commands;
pub mod composer;
pub mod decorations;
pub mod endpoint;
pub mod entities;
pub mod files;
pub mod imports;
pub mod json;
pub mod media;
pub mod lists;
mod limits;
pub mod moves;
mod packed;
pub use limits::MEMORY_CAP;
pub mod pages;
pub mod picks;
pub mod regex;
pub mod session;
pub mod system;
pub mod tabs;
pub mod voice;
pub mod recording;
pub mod sharing;

use std::{
   borrow::Cow,
   collections::{
      BTreeMap,
      BTreeSet,
   },
   panic::{
      self,
      AssertUnwindSafe,
   },
   path::{
      Path,
      PathBuf,
   },
   pin::Pin,
   sync::{
      Arc,
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
      Weak,
      atomic::{
         AtomicBool,
         AtomicU64,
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

use session::{
   Clock,
   Io,
   Live,
   Session,
};
use sha2::Digest;
use wasmtime::{
   Config,
   Engine,
   Store,
   component::{
      Component,
      HasSelf,
      InstancePre,
      Linker,
      ResourceTable,
      types::ComponentItem,
   },
};

use crate::{
   Chosen,
   Header,
   PluginInfo,
   PluginPlatform,
   PluginState,
   Setting,
   permissions::{
      Permission,
      Permissions,
   },
};

pub const OWNED: u64 = 1 << 63;

const INSTANTIATE_BUDGET: Duration = Duration::from_secs(5);

const COMPILERS: usize = 8;

const READERS: usize = 8;

const BACKOFF: [Duration; 3] = [
   Duration::from_secs(1),
   Duration::from_secs(5),
   Duration::from_secs(30),
];

#[derive(Debug, flub::Error)]
pub enum WasmError {
   #[error("{name}: not a component wasmtime can compile: {message}")]
   Compile { name: String, message: String },
   #[error("{name}: imports {import}, which no grant provides")]
   UnknownImport { name: String, import: String },
   #[error("{name}: the velacord:manifest section is missing or not JSON")]
   Manifest { name: String },
   #[error("{name}: needs Velacord {min} or newer")]
   TooOld { name: String, min: String },
   #[error("{name}: needs a newer Velacord ({detail})")]
   Outdated { name: String, detail: String },
   #[error("{name}: {message}")]
   Start { name: String, message: String },
   #[error("the wasm host is not running")]
   NotStarted,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Manifest {
   #[serde(default)]
   platform:    PluginPlatform,
   description: Option<String>,
   version:     Option<String>,
   author:      Option<String>,
   #[serde(default)]
   enabled:     Option<bool>,
   min_velacord: Option<String>,
   #[serde(default)]
   restart:     bool,
}

impl Manifest {
   fn starts(&self, toggled: Option<bool>) -> bool {
      toggled.unwrap_or_else(|| self.enabled != Some(false))
   }
}

const GRANTED: [(&str, Option<Permission>); 32] = [
   ("types", None),
   ("entities", None),
   ("host", None),
   ("log", None),
   ("storage", None),
   ("settings", None),
   ("ui", None),
   ("tweaks", None),
   ("appearance", None),
   ("commands", None),
   ("regex", None),
   ("json", None),
   ("gateway", Some(Permission::Gateway)),
   ("stores", Some(Permission::Gateway)),
   ("rewrite", Some(Permission::Rewrite)),
   ("discord", Some(Permission::DiscordRead)),
   ("discord-write", Some(Permission::DiscordWrite)),
   ("http", Some(Permission::Http)),
   ("messages", Some(Permission::Messages)),
   ("native", Some(Permission::Native)),
   ("gateway-send", Some(Permission::GatewaySend)),
   ("audio", Some(Permission::Audio)),
   ("navigation", Some(Permission::Navigation)),
   ("presence", Some(Permission::Presence)),
   ("voice", Some(Permission::Voice)),
   ("recording", Some(Permission::Recording)),
   ("sharing", Some(Permission::Sharing)),
   ("lists", None),
   ("system", None),
   ("composer", Some(Permission::Messages)),
   ("lifecycle", None),
   ("settings-handler", None),
];

pub struct Guest {
   plugin:   Arc<Shared>,
   session:  Weak<Session>,
   table:    ResourceTable,
   holds:    BTreeMap<String, imports::Held>,
   gif_handler:   bool,
   emoji_handler: bool,
   sticker_handler: bool,
   voice_handler: bool,
   blocking: bool,
   burst:    Duration,
   cpu_at:   Duration,
   allowed:  Duration,
   refused:  Option<String>,
   limits:   limits::Limits,
}

pub struct Shared {
   name:        String,
   permissions: Arc<Permissions>,
   specs:       Mutex<Vec<bindings::velacord::plugin::settings::Spec>>,
   id_lists:    Mutex<BTreeMap<String, crate::IdKind>>,
   chosen:      Mutex<BTreeMap<String, Chosen>>,
   storage:     PathBuf,
   io:          Mutex<Io>,
   stored:      Arc<Mutex<imports::Stored>>,
   answer:      Mutex<Option<(u16, Vec<u8>)>>,
   memory_peak: std::sync::atomic::AtomicUsize,
}

pub struct Exports {
   lifecycle:     handlers::lifecycle::Guest,
   settings:      Option<handlers::settings_handler::Guest>,
   ui:            Option<handlers::ui_handler::Guest>,
   menu:          Option<handlers::menu_handler::Guest>,
   gateway:       Option<handlers::gateway_handler::Guest>,
   rewrite:       Option<handlers::rewrite_handler::Guest>,
   discord:       Option<handlers::discord_handler::Guest>,
   discord_write: Option<handlers::discord_write_handler::Guest>,
   messages:      Option<handlers::messages_handler::Guest>,
   commands:      Option<handlers::commands_handler::Guest>,
   arguments:     Option<handlers::arguments_handler::Guest>,
   suggestions:   Option<handlers::suggestions_handler::Guest>,
   invocations:   Option<handlers::invocations_handler::Guest>,
   option_hints:  Option<handlers::option_suggestions_handler::Guest>,
   gif:           Option<handlers::gif_handler::Guest>,
   emoji:         Option<handlers::emoji_handler::Guest>,
   sticker:       Option<handlers::sticker_handler::Guest>,
   voice:         Option<handlers::voice_join_handler::Guest>,
   account:       Option<handlers::account_handler::Guest>,
   stopping:      Option<handlers::stopping_handler::Guest>,
   gateway_send:  Option<handlers::gateway_send_handler::Guest>,
   composer:      Option<handlers::composer_handler::Guest>,
   dm_list:       Option<handlers::dm_list_handler::Guest>,
}

use bindings::exports::velacord::plugin as handlers;

impl Exports {
   fn load(
      store: &mut Store<Guest>,
      pre: &wasmtime::component::InstancePre<Guest>,
      instance: &wasmtime::component::Instance,
   ) -> wasmtime::Result<Self> {
      macro_rules! optional {
         ($interface:ident) => {
            handlers::$interface::GuestIndices::new(pre)
               .ok()
               .map(|indices| indices.load(&mut *store, instance))
               .transpose()?
         };
      }
      Ok(Self {
         lifecycle:     handlers::lifecycle::GuestIndices::new(pre)?.load(&mut *store, instance)?,
         settings:      optional!(settings_handler),
         ui:            optional!(ui_handler),
         menu:          optional!(menu_handler),
         gateway:       optional!(gateway_handler),
         rewrite:       optional!(rewrite_handler),
         discord:       optional!(discord_handler),
         discord_write: optional!(discord_write_handler),
         messages:      optional!(messages_handler),
         commands:      optional!(commands_handler),
         arguments:     optional!(arguments_handler),
         suggestions:   optional!(suggestions_handler),
         invocations:   optional!(invocations_handler),
         option_hints:  optional!(option_suggestions_handler),
         gif:           optional!(gif_handler),
         emoji:         optional!(emoji_handler),
         sticker:       optional!(sticker_handler),
         voice:         optional!(voice_join_handler),
         account:       optional!(account_handler),
         stopping:      optional!(stopping_handler),
         gateway_send:  optional!(gateway_send_handler),
         composer:      optional!(composer_handler),
         dm_list:       optional!(dm_list_handler),
      })
   }
}

type Job = Box<
   dyn for<'a> FnOnce(
         &'a wasmtime::component::Accessor<Guest>,
         Arc<Exports>,
      ) -> Pin<Box<dyn Future<Output = wasmtime::Result<()>> + Send + 'a>>
      + Send,
>;

enum Lifecycle {
   Unsupported { requested: bool },
   Off,
   Starting { token: u64, traps: u32 },
   Running { session: Arc<Session>, traps: u32 },
   Backoff { token: u64, traps: u32 },
   Failed(String),
}

const TIDY_UP_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

fn token() -> u64 {
   static NEXT: AtomicU64 = AtomicU64::new(1);
   NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(crate) struct Plugin {
   shared: Arc<Shared>,
   print:  Print,
   header: Header,
   state:  Mutex<Lifecycle>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Print {
   sha: [u8; 32],
   crc: u32,
}

impl Print {
   fn of(bytes: &[u8]) -> Self {
      Self {
         sha: sha2::Sha256::digest(bytes).into(),
         crc: crc32fast::hash(bytes),
      }
   }
}

struct Found {
   print:    Print,
   size:     usize,
   manifest: Result<Manifest, WasmError>,
   grants:   Result<Permissions, WasmError>,
   file:     Option<PathBuf>,
}

impl Found {
   fn of(name: &str, bytes: &[u8], file: Option<PathBuf>) -> Self {
      Self {
         print: Print::of(bytes),
         size: bytes.len(),
         manifest: vet(name, bytes),
         grants: grants_of(name, bytes),
         file,
      }
   }
}

pub(super) struct Checked {
   print:       Print,
   manifest:    Manifest,
   code:        Code,
   permissions: Permissions,
}

enum Code {
   Linked(InstancePre<Guest>),
   Deferred,
   Foreign,
}

pub struct Host {
   engine:  Engine,
   linker:  Linker<Guest>,
   plugins: Mutex<BTreeMap<String, Arc<Plugin>>>,
   bundled: Mutex<BTreeMap<String, Arc<[u8]>>>,
   clock:   Clock,
   cache:   PathBuf,
}

static HOST: OnceLock<Host> = OnceLock::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
   mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[must_use]
pub fn host() -> Option<&'static Host> {
   HOST.get()
}

pub fn start(home: &Path) -> Result<&'static Host, WasmError> {
   if let Some(host) = HOST.get() {
      return Ok(host);
   }
   let failed = |name: &str| {
      let name = name.to_owned();
      move |err: wasmtime::Error| {
         WasmError::Start {
            name,
            message: err.to_string(),
         }
      }
   };
   let mut config = Config::new();
   config
      .wasm_component_model_async(true)
      .concurrency_support(true)
      .epoch_interruption(true)
      .max_wasm_stack(256 << 10);
   if cfg!(target_pointer_width = "64") {
      config.memory_reservation(128 << 20);
   }
   let pulley = if cfg!(target_pointer_width = "32") {
      Some("pulley32")
   } else if cfg!(target_os = "ios") {
      config.signals_based_traps(false);
      Some("pulley64")
   } else {
      None
   };
   if let Some(pulley) = pulley {
      config.target(pulley).map_err(failed("engine"))?;
   }
   let engine = Engine::new(&config).map_err(failed("engine"))?;
   let mut linker = Linker::new(&engine);
   bindings::Plugin::add_to_linker::<Guest, HasSelf<Guest>>(&mut linker, |guest| guest)
      .map_err(failed("linker"))?;
   let cache = home.join("cache").join("wasm").join(format!(
      "{:016x}",
      hash(&engine.precompile_compatibility_hash())
   ));
   let threads = |err: std::io::Error| {
      WasmError::Start {
         name:    "threads".to_owned(),
         message: err.to_string(),
      }
   };
   let clock = Clock::start(engine.clone()).map_err(threads)?;
   session::start_exec().map_err(threads)?;
   Ok(HOST.get_or_init(|| {
      Host {
         engine,
         linker,
         plugins: Mutex::new(BTreeMap::new()),
         bundled: Mutex::new(BTreeMap::new()),
         clock,
         cache,
      }
   }))
}

fn read_plugins(dir: &Path) -> Vec<(String, std::io::Result<Found>)> {
   let files = std::fs::read_dir(dir)
      .into_iter()
      .flatten()
      .filter_map(Result::ok)
      .map(|entry| entry.path())
      .filter(|path| path.extension().is_some_and(|ext| ext == "wasm"))
      .filter_map(|path| Some((path.file_stem()?.to_str()?.to_owned(), path)))
      .collect::<Vec<_>>();
   let threads = thread::available_parallelism()
      .map_or(1, std::num::NonZero::get)
      .min(READERS);
   let contents = crate::parallel::map(&files, threads, |(name, path)| {
      std::fs::read(path)
         .map(|bytes| Found::of(name, &crate::seal::open(bytes), Some(path.clone())))
   });
   files
      .into_iter()
      .zip(contents)
      .map(|((name, _), bytes)| (name, bytes))
      .collect()
}

fn hash(value: &impl std::hash::Hash) -> u64 {
   use std::hash::{
      BuildHasher,
      BuildHasherDefault,
      DefaultHasher,
   };
   BuildHasherDefault::<DefaultHasher>::default().hash_one(value)
}

impl Host {
   fn compile_missing(
      &self,
      found: &BTreeMap<String, std::io::Result<Found>>,
      saved: &SavedChoices,
   ) {
      if cfg!(target_os = "android") {
         return;
      }
      let mut plugins = found
         .iter()
         .filter_map(|(name, wasm)| {
            let wasm = wasm.as_ref().ok()?;
            let manifest = wasm.manifest.as_ref().ok()?;
            (manifest.platform.supported() && manifest.starts(saved.toggled(name)))
               .then_some((name, wasm))
         })
         .collect::<Vec<_>>();
      plugins.sort_by_key(|(_, wasm)| std::cmp::Reverse(wasm.size));
      let threads = thread::available_parallelism()
         .map_or(1, std::num::NonZero::get)
         .min(COMPILERS)
         .min(plugins.len());
      if threads < 2 {
         return;
      }
      if let Err(err) = std::fs::create_dir_all(&self.cache) {
         log::warn!(
            "wasm: no code cache at {}, compiling plugins one at a time: {err}",
            self.cache.display()
         );
         return;
      }
      let next = AtomicUsize::new(0);
      let unwritable = AtomicBool::new(false);
      let work = || {
         while let Some((name, wasm)) = plugins.get(next.fetch_add(1, Ordering::Relaxed)) {
            if unwritable.load(Ordering::Relaxed) {
               continue;
            }
            let cached = self.cache_path(&wasm.print);
            if !cached.exists() {
               let built = panic::catch_unwind(AssertUnwindSafe(|| {
                  let bytes = self.read_again(name, &wasm.print, wasm.file.clone())?;
                  self.build(name, &bytes, &cached)
               }));
               if matches!(built, Ok(Ok(_))) && !cached.exists() {
                  unwritable.store(true, Ordering::Relaxed);
               }
            }
         }
      };
      thread::scope(|scope| {
         for _ in 0..threads {
            if let Err(err) = thread::Builder::new()
               .name("velacord-wasm-compile".to_owned())
               .spawn_scoped(scope, work)
            {
               log::warn!("wasm: could not start a compile thread: {err}");
            }
         }
      });
   }

   fn compile<'a>(
      &self,
      name: &str,
      print: &Print,
      bytes: impl FnOnce() -> Result<Cow<'a, [u8]>, WasmError>,
   ) -> Result<Component, WasmError> {
      let cached = self.cache_path(print);
      match self.cached(name, &cached) {
         Some(component) => Ok(component),
         None => {
            let built = self.build(name, &bytes()?, &cached)?;
            Ok(self.cached(name, &cached).unwrap_or(built))
         },
      }
   }

   fn file_of(&self, name: &str, print: &Print) -> Result<Cow<'static, [u8]>, WasmError> {
      let file = crate::state().map(|state| state.plugins_dir().join(format!("{name}.wasm")));
      self.read_again(name, print, file)
   }

   fn read_again(
      &self,
      name: &str,
      print: &Print,
      file: Option<PathBuf>,
   ) -> Result<Cow<'static, [u8]>, WasmError> {
      let same = |bytes: &Vec<u8>| Print::of(bytes) == *print;
      file
         .and_then(|file| std::fs::read(file).ok())
         .map(crate::seal::open)
         .filter(same)
         .or_else(|| self.bundled(name).map(|bytes| bytes.to_vec()).filter(same))
         .map(Cow::Owned)
         .ok_or_else(|| {
            WasmError::Start {
               name:    name.to_owned(),
               message: "its file is gone or was changed. Restart Discord, or install it again \
                         from the plugin catalog"
                  .to_owned(),
            }
         })
   }

   fn sweep_cache(&self, found: &BTreeMap<String, std::io::Result<Found>>) {
      let keep = found
         .values()
         .filter_map(|wasm| wasm.as_ref().ok())
         .map(|wasm| self.cache_path(&wasm.print))
         .collect::<std::collections::BTreeSet<_>>();
      let current = self.cache.clone();
      let spawned = thread::Builder::new().name("velacord-wasm-sweep".to_owned()).spawn(move || {
         let Some(root) = current.parent() else {
            return;
         };
         let mut freed = 0u64;
         for entry in std::fs::read_dir(root).into_iter().flatten().filter_map(Result::ok) {
            let path = entry.path();
            if path != current && path.is_dir() {
               freed += std::fs::remove_dir_all(&path).map_or(0, |()| 1);
            }
         }
         for entry in std::fs::read_dir(&current).into_iter().flatten().filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "cwasm") && !keep.contains(&path) {
               freed += std::fs::remove_file(&path).map_or(0, |()| 1);
            }
         }
         if freed > 0 {
            log::info!("wasm: removed {freed} outdated compiled plugins");
         }
      });
      if let Err(err) = spawned {
         log::warn!("wasm: could not clean the code cache: {err}");
      }
   }

   fn cache_path(&self, print: &Print) -> PathBuf {
      self.cache.join(format!("{}.cwasm", crate::hex(&print.sha)))
   }

   fn cached(&self, name: &str, cached: &Path) -> Option<Component> {
      match unsafe { Component::deserialize_file(&self.engine, cached) } {
         Ok(component) => Some(component),
         Err(err) => {
            if cached.exists() {
               log::warn!("wasm: cached code for {name} did not load, compiling again: {err:#}");
            }
            None
         },
      }
   }

   fn build(&self, name: &str, bytes: &[u8], cached: &Path) -> Result<Component, WasmError> {
      let started = Instant::now();
      let component = Component::new(&self.engine, bytes).map_err(|err| {
         WasmError::Compile {
            name:    name.to_owned(),
            message: format!("{err:#}"),
         }
      })?;
      log::info!("wasm: compiled {name} in {:?}", started.elapsed());
      if let Ok(code) = component.serialize()
         && std::fs::create_dir_all(&self.cache).is_ok()
         && let Err(err) = crate::atomic_file::replace(cached, &code)
      {
         log::warn!("wasm: could not cache {name}: {err}");
      }
      Ok(component)
   }

   fn grants(&self, name: &str, component: &Component) -> Result<BTreeSet<Permission>, WasmError> {
      let mut grants = BTreeSet::new();
      for (import, item) in component.component_type().imports(&self.engine) {
         if !matches!(item.ty, ComponentItem::ComponentInstance(_)) {
            continue;
         }
         let interface = import
            .strip_prefix("velacord:plugin/")
            .and_then(|rest| rest.split('@').next());
         let Some((_, grant)) =
            interface.and_then(|interface| GRANTED.iter().find(|(known, _)| *known == interface))
         else {
            return Err(WasmError::UnknownImport {
               name:   name.to_owned(),
               import: import.to_owned(),
            });
         };
         grants.extend(*grant);
      }
      Ok(grants)
   }

   pub(super) fn check(&self, name: &str, bytes: &[u8]) -> Result<Checked, WasmError> {
      let manifest = vet(name, bytes)?;
      self.checked(name, Print::of(bytes), manifest, || Ok(Cow::Borrowed(bytes)))
   }

   fn checked<'a>(
      &self,
      name: &str,
      print: Print,
      manifest: Manifest,
      bytes: impl FnOnce() -> Result<Cow<'a, [u8]>, WasmError>,
   ) -> Result<Checked, WasmError> {
      if !manifest.platform.supported() {
         let bytes = bytes()?;
         if !wasmparser::Parser::is_component(&bytes) {
            return Err(WasmError::Compile {
               name: name.to_owned(),
               message: "expected a WebAssembly component".to_owned(),
            });
         }
         wasmparser::Validator::new()
            .validate_all(&bytes)
            .map_err(|err| WasmError::Compile {
               name:    name.to_owned(),
               message: err.to_string(),
            })?;
         return Ok(Checked {
            print,
            manifest,
            code: Code::Foreign,
            permissions: grants_of(name, &bytes)?,
         });
      }
      let (pre, grants) = self.link(name, &print, bytes)?;
      Ok(Checked {
         print,
         manifest,
         code: Code::Linked(pre),
         permissions: Permissions::Declared(grants),
      })
   }

   fn link<'a>(
      &self,
      name: &str,
      print: &Print,
      bytes: impl FnOnce() -> Result<Cow<'a, [u8]>, WasmError>,
   ) -> Result<(InstancePre<Guest>, BTreeSet<Permission>), WasmError> {
      let component = self.compile(name, print, bytes)?;
      let grants = self.grants(name, &component)?;
      let pre = self.linker.instantiate_pre(&component).map_err(|err| {
         WasmError::Outdated {
            name:   name.to_owned(),
            detail: err.to_string(),
         }
      })?;
      if let Err(err) = handlers::lifecycle::GuestIndices::new(&pre) {
         return Err(WasmError::Start {
            name:    name.to_owned(),
            message: format!("{err:#}"),
         });
      }
      Ok((pre, grants))
   }

   pub fn load(
      &'static self,
      name: &str,
      bytes: Vec<u8>,
      choices: Choices,
   ) -> Result<bool, WasmError> {
      let found = Found::of(name, &bytes, None);
      self.load_found(name, found, choices, |_| Ok(Cow::Owned(bytes)))
   }

   fn load_found<'a>(
      &'static self,
      name: &str,
      found: Found,
      choices: Choices,
      bytes: impl FnOnce(Option<PathBuf>) -> Result<Cow<'a, [u8]>, WasmError>,
   ) -> Result<bool, WasmError> {
      let state = crate::state().ok_or(WasmError::NotStarted)?;
      let Found { print, manifest, grants, file, .. } = found;
      let manifest = manifest?;
      let checked = if manifest.platform.supported() && !manifest.starts(choices.enabled) {
         Checked {
            print,
            manifest,
            code: Code::Deferred,
            permissions: grants?,
         }
      } else {
         self.checked(name, print, manifest, || bytes(file))?
      };
      Ok(self.load_checked(name, choices, checked, state.storage_path(name)))
   }

   pub(super) fn load_checked(
      &'static self,
      name: &str,
      choices: Choices,
      checked: Checked,
      storage: PathBuf,
   ) -> bool {
      let Checked {
         print,
         manifest,
         code,
         permissions,
      } = checked;
      let Choices { enabled, chosen } = choices;
      let requested = manifest.starts(enabled);
      let header = Header {
         platform:    manifest.platform,
         description: manifest.description,
         version:     manifest.version,
         author:      manifest.author,
         default_off: manifest.enabled == Some(false),
         min_velacord: manifest.min_velacord,
         restart:     manifest.restart,
      };
      let token = token();
      let plugin = Arc::new(Plugin {
         shared: Arc::new(Shared {
            name:        name.to_owned(),
            permissions: Arc::new(permissions),
            specs:       Mutex::new(Vec::new()),
            id_lists:    Mutex::new(BTreeMap::new()),
            chosen:      Mutex::new(chosen),
            stored:      imports::stored(&storage),
            storage,
            io:          Mutex::default(),
            answer:      Mutex::new(None),
            memory_peak: std::sync::atomic::AtomicUsize::new(0),
         }),
         print,
         header,
         state: Mutex::new(if matches!(code, Code::Foreign) {
            Lifecycle::Unsupported { requested }
         } else if requested {
            Lifecycle::Starting { token, traps: 0 }
         } else {
            Lifecycle::Off
         }),
      });
      let previous = lock(&self.plugins).insert(name.to_owned(), Arc::clone(&plugin));
      if let Some(previous) = previous {
         previous.stop(Lifecycle::Off);
      }
      let (Code::Linked(pre), true) = (code, requested) else {
         return false;
      };
      self.boot(&plugin, &pre, token);
      true
   }

   fn boot(&'static self, plugin: &Arc<Plugin>, pre: &InstancePre<Guest>, token: u64) {
      let session = Arc::new(Session::new(
         Arc::clone(&plugin.shared),
         Arc::downgrade(plugin),
      ));
      let guest = Guest {
         plugin:   Arc::clone(&plugin.shared),
         session:  Arc::downgrade(&session),
         table:    ResourceTable::new(),
         holds:    BTreeMap::new(),
         gif_handler:   false,
         emoji_handler: false,
         sticker_handler: false,
         voice_handler: false,
         blocking: false,
         burst:    Duration::ZERO,
         cpu_at:   Duration::ZERO,
         allowed:  Duration::ZERO,
         refused:  None,
         limits:   limits::Limits::new(limits::MEMORY_CAP),
      };
      let mut store = session::store(&self.engine, guest);
      session::arm(&mut store, INSTANTIATE_BUDGET);
      self.clock.enter();
      let instance = futures::executor::block_on(pre.instantiate_async(&mut store))
         .and_then(|instance| Exports::load(&mut store, pre, &instance));
      self.clock.leave();
      let instance = match instance {
         Ok(instance) => Arc::new(instance),
         Err(err) => {
            plugin.fail_start(token, format!("{err:#}"));
            return;
         },
      };
      {
         let mut state = lock(&plugin.state);
         let Lifecycle::Starting { token: now, traps } = *state else {
            return;
         };
         if now != token {
            return;
         }
         store.data_mut().gif_handler = instance.gif.is_some();
         store.data_mut().emoji_handler = instance.emoji.is_some();
         store.data_mut().sticker_handler = instance.sticker.is_some();
         store.data_mut().voice_handler = instance.voice.is_some();
         session.start(Live { store, instance });
         *state = Lifecycle::Running {
            session: Arc::clone(&session),
            traps,
         };
      }
      session.run(Box::new(move |accessor, instance| {
         Box::pin(async move {
            let started = instance.lifecycle.call_init(accessor).await?;
            if let Err(message) = started {
               accessor.with(|mut access| access.get().refused = Some(message));
            }
            Ok(())
         })
      }));
   }

   fn restart(&'static self, plugin: &Arc<Plugin>, token: u64) {
      let name = &plugin.shared.name;
      let print = &plugin.print;
      let linked = self.link(name, print, || self.file_of(name, print)).and_then(|(pre, grants)| {
         match &*plugin.shared.permissions {
            Permissions::Declared(declared) if *declared == grants => Ok(pre),
            _ => {
               Err(WasmError::Start {
                  name:    name.clone(),
                  message: "its code asks for other grants than its import names".to_owned(),
               })
            },
         }
      });
      match linked {
         Ok(pre) => self.boot(plugin, &pre, token),
         Err(err) => plugin.fail_start(token, err.to_string()),
      }
   }

   fn plugin(&self, name: &str) -> Option<Arc<Plugin>> {
      lock(&self.plugins).get(name).cloned()
   }

   #[must_use]
   pub fn ships(&self, name: &str) -> bool {
      lock(&self.bundled).contains_key(name)
   }

   #[must_use]
   pub fn bundled(&self, name: &str) -> Option<Arc<[u8]>> {
      lock(&self.bundled).get(name).cloned()
   }

   #[must_use]
   pub fn code_crc(&self, name: &str) -> Option<u32> {
      self.plugin(name).map(|plugin| plugin.print.crc)
   }

   #[must_use]
   pub fn code_sha256(&self, name: &str) -> Option<String> {
      self.plugin(name).map(|plugin| crate::hex(&plugin.print.sha))
   }

   #[must_use]
   pub fn runs(&self, name: &str, bytes: &[u8]) -> Option<bool> {
      self.plugin(name).map(|plugin| plugin.print == Print::of(bytes))
   }

   #[must_use]
   pub fn memory_peak(&self, name: &str) -> Option<usize> {
      self
         .plugin(name)
         .map(|plugin| plugin.shared.memory_peak.load(std::sync::atomic::Ordering::Relaxed))
         .filter(|peak| *peak > 0)
   }

   #[must_use]
   pub fn permissions(&self, name: &str) -> Option<Arc<Permissions>> {
      self
         .plugin(name)
         .map(|plugin| Arc::clone(&plugin.shared.permissions))
   }

   #[must_use]
   pub fn owns(&self, name: &str) -> bool {
      lock(&self.plugins).contains_key(name)
   }

   #[must_use]
   pub fn plugins(&self) -> Vec<PluginInfo> {
      lock(&self.plugins)
         .values()
         .map(|plugin| plugin.info())
         .collect()
   }

   pub fn set_enabled(&'static self, name: &str, enabled: bool) -> Result<(), crate::ToggleError> {
      let plugin = self.plugin(name).ok_or(crate::ToggleError::Missing)?;
      if !plugin.header.platform.supported() {
         return Err(crate::ToggleError::Unsupported);
      }
      if !enabled {
         plugin.let_tidy_up();
         plugin.stop(Lifecycle::Off);
         return Ok(());
      }
      let token = token();
      {
         let mut state = lock(&plugin.state);
         if !matches!(*state, Lifecycle::Off | Lifecycle::Failed(_)) {
            return Ok(());
         }
         *state = Lifecycle::Starting { token, traps: 0 };
      }
      self.restart(&plugin, token);
      Ok(())
   }

   pub fn load_installed(
      &'static self,
      dir: &Path,
      choices_path: &Path,
      bundled: BTreeMap<String, Vec<u8>>,
   ) -> Vec<String> {
      let began = Instant::now();
      lock(&self.bundled).extend(
         bundled
            .iter()
            .map(|(name, bytes)| (name.clone(), Arc::<[u8]>::from(bytes.as_slice()))),
      );
      let mut found = bundled
         .into_iter()
         .map(|(name, bytes)| {
            let found = Found::of(&name, &bytes, None);
            (name, Ok(found))
         })
         .collect::<BTreeMap<_, _>>();
      found.extend(read_plugins(dir));
      let (count, read) = (found.len(), began.elapsed());
      let mut saved = SavedChoices::read(choices_path);
      if let Ok(saved) = &saved {
         self.compile_missing(&found, saved);
      }
      self.sweep_cache(&found);
      let compiled = began.elapsed();
      let mut names = Vec::new();
      for (name, wasm) in found {
         let loaded = wasm
            .map_err(|err| {
               WasmError::Start {
                  name:    name.clone(),
                  message: err.to_string(),
               }
            })
            .and_then(|wasm| {
               let choices = saved
                  .as_mut()
                  .map(|saved| saved.take(&name))
                  .map_err(|message| {
                     WasmError::Start {
                        name:    name.clone(),
                        message: message.clone(),
                     }
                  })?;
               let print = wasm.print;
               self.load_found(&name, wasm, choices, |file| self.read_again(&name, &print, file))
            });
         match loaded {
            Ok(true) => names.push(name),
            Ok(false) => {},
            Err(err) => log::error!("{err}, loading the other plugins"),
         }
      }
      log::info!(
         "wasm: {count} plugins read in {read:?}, compiled in {:?}, {} started in {:?}",
         compiled.saturating_sub(read),
         names.len(),
         began.elapsed().saturating_sub(compiled)
      );
      names
   }

   pub fn reload(&'static self, name: &str) {
      let Some(plugin) = self.plugin(name) else {
         return;
      };
      let token = token();
      let old = {
         let mut state = lock(&plugin.state);
         if matches!(*state, Lifecycle::Off | Lifecycle::Unsupported { .. }) {
            return;
         }
         std::mem::replace(&mut *state, Lifecycle::Starting { token, traps: 0 })
      };
      if let Lifecycle::Running { session, .. } = old {
         session.close();
      }
      crate::native::unload(name);
      self.restart(&plugin, token);
   }

   #[must_use]
   pub fn toggled(&self) -> (Vec<String>, Vec<String>) {
      let (mut enabled, mut disabled) = (Vec::new(), Vec::new());
      for (name, plugin) in lock(&self.plugins).iter() {
         match (plugin.header.default_off, plugin.requested()) {
            (true, true) => enabled.push(name.clone()),
            (false, false) => disabled.push(name.clone()),
            _ => {},
         }
      }
      (enabled, disabled)
   }

   pub fn unload(&self, name: &str) {
      let plugin = lock(&self.plugins).remove(name);
      if let Some(plugin) = plugin {
         plugin.stop(Lifecycle::Off);
      }
   }

   pub fn let_tidy_up(&self, name: &str) {
      if let Some(plugin) = self.plugin(name) {
         plugin.let_tidy_up();
      }
   }

   pub fn set_setting(&self, name: &str, key: &str, value: Chosen) {
      let Some(plugin) = self.plugin(name) else {
         return;
      };
      lock(&plugin.shared.chosen).insert(key.to_owned(), value.clone());
      let key = key.to_owned();
      let Some(session) = plugin.session() else {
         return;
      };
      session.run(Box::new(move |accessor, instance| {
         Box::pin(async move {
            accessor.with(|mut access| access.get().sync_holds());
            match instance.settings.as_ref() {
               Some(handler) => {
                  handler
                     .call_on_change(accessor, key, imports::value_of(&value))
                     .await
               },
               None => Ok(()),
            }
         })
      }));
   }

   pub fn press(&self, name: &str, key: &str) {
      let Some(plugin) = self.plugin(name) else {
         return;
      };
      let key = key.to_owned();
      let Some(session) = plugin.session() else {
         return;
      };
      session.run(Box::new(move |accessor, instance| {
         Box::pin(async move {
            match instance.settings.as_ref() {
               Some(handler) => handler.call_on_press(accessor, key).await,
               None => Ok(()),
            }
         })
      }));
   }

   pub fn account_switched(&self, user: u64) {
      let plugins = lock(&self.plugins).values().cloned().collect::<Vec<_>>();
      for session in plugins.iter().filter_map(|plugin| plugin.session()) {
         session.run(Box::new(move |accessor, instance| {
            Box::pin(async move {
               match instance.account.as_ref() {
                  Some(handler) => handler.call_switched(accessor, user).await,
                  None => Ok(()),
               }
            })
         }));
      }
   }

   pub fn dm_event(&self, event: crate::lists::DmEvent) {
      let plugins = lock(&self.plugins).values().cloned().collect::<Vec<_>>();
      for session in plugins.iter().filter_map(|plugin| plugin.session()) {
         session.run(Box::new(move |accessor, instance| {
            Box::pin(async move {
               let Some(handler) = instance.dm_list.as_ref() else {
                  return Ok(());
               };
               match event {
                  crate::lists::DmEvent::Toggled { id, collapsed } => {
                     handler.call_on_heading_toggled(accessor, id, collapsed).await
                  },
                  crate::lists::DmEvent::Chosen { id, action } => {
                     handler
                        .call_on_heading_action(accessor, id, lists::heading_action(action))
                        .await
                  },
               }
            })
         }));
      }
   }

   #[must_use]
   pub fn chosen(&self) -> BTreeMap<String, BTreeMap<String, Chosen>> {
      lock(&self.plugins)
         .iter()
         .map(|(name, plugin)| (name.clone(), lock(&plugin.shared.chosen).clone()))
         .filter(|(_, chosen)| !chosen.is_empty())
         .collect()
   }
}

impl Plugin {
   fn session(&self) -> Option<Arc<Session>> {
      match &*lock(&self.state) {
         Lifecycle::Running { session, .. } => Some(Arc::clone(session)),
         _ => None,
      }
   }

   fn requested(&self) -> bool {
      match *lock(&self.state) {
         Lifecycle::Unsupported { requested } => requested,
         Lifecycle::Off => false,
         _ => true,
      }
   }

   fn let_tidy_up(&self) {
      let Some(session) = self.session().filter(|session| session.wants_to_tidy_up()) else {
         return;
      };
      let (done, waiting) = std::sync::mpsc::channel::<()>();
      session.run(Box::new(move |accessor, instance| {
         Box::pin(async move {
            let outcome = match instance.stopping.as_ref() {
               Some(handler) => handler.call_stopping(accessor).await,
               None => Ok(()),
            };
            drop(done);
            outcome
         })
      }));
      if waiting.recv_timeout(TIDY_UP_WAIT) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
         log::warn!("[{}] did not finish tidying up in time", self.shared.name);
      }
   }

   fn stop(&self, next: Lifecycle) {
      let old = std::mem::replace(&mut *lock(&self.state), next);
      if let Lifecycle::Running { session, .. } = old {
         session.close();
      }
      crate::native::unload(&self.shared.name);
      media::plugin_stopped(&self.shared.name);
      imports::image_zoom_stopped(&self.shared.name);
      imports::volume_boost_stopped(&self.shared.name);
   }

   fn fail_start(&self, token: u64, message: String) {
      let mut state = lock(&self.state);
      if matches!(*state, Lifecycle::Starting { token: now, .. } if now == token) {
         log::error!("[{}] {message}", self.shared.name);
         *state = Lifecycle::Failed(message);
      }
   }

   fn failed_by(&self, session: &Arc<Session>, message: String) {
      let mut state = lock(&self.state);
      if !matches!(&*state, Lifecycle::Running { session: now, .. } if Arc::ptr_eq(now, session)) {
         return;
      }
      log::error!("[{}] {message}", self.shared.name);
      let old = std::mem::replace(&mut *state, Lifecycle::Failed(message));
      drop(state);
      if let Lifecycle::Running { session, .. } = old {
         session.close();
      }
      crate::native::unload(&self.shared.name);
      media::plugin_stopped(&self.shared.name);
   }

   fn trapped_in(self: &Arc<Self>, session: &Arc<Session>, err: &wasmtime::Error) {
      let name = &self.shared.name;
      let mut state = lock(&self.state);
      let Lifecycle::Running { session: now, traps } = &*state else {
         return;
      };
      if !Arc::ptr_eq(now, session) {
         return;
      }
      let traps = traps + 1;
      let Some(wait) = BACKOFF.get(traps as usize - 1).copied() else {
         log::error!("[{name}] turned off after trapping {traps} times: {err:#}");
         let old = std::mem::replace(
            &mut *state,
            Lifecycle::Failed(format!("trapped {traps} times, last: {err:#}")),
         );
         drop(state);
         if let Lifecycle::Running { session, .. } = old {
            session.close();
         }
         crate::native::unload(name);
         return;
      };
      log::error!("[{name}] trapped, restarting in {wait:?}: {err:#}");
      let token = token();
      let old = std::mem::replace(&mut *state, Lifecycle::Backoff { token, traps });
      drop(state);
      if let Lifecycle::Running { session, .. } = old {
         session.close();
      }
      crate::native::unload(name);
      let (Some(exec), Some(host)) = (session::exec(), host()) else {
         return;
      };
      let plugin = Arc::downgrade(self);
      exec.after(
         wait,
         Box::new(move || {
            let Some(plugin) = plugin.upgrade() else {
               return;
            };
            {
               let mut state = lock(&plugin.state);
               let Lifecycle::Backoff { token: now, traps } = *state else {
                  return;
               };
               if now != token {
                  return;
               }
               *state = Lifecycle::Starting { token, traps };
            }
            let starting = Arc::clone(&plugin);
            if let Err(err) = std::thread::Builder::new()
               .name("velacord-wasm-restart".to_owned())
               .spawn(move || host.restart(&starting, token))
            {
               plugin.fail_start(token, format!("no restart thread: {err}"));
            }
         }),
      );
   }

   fn info(&self) -> PluginInfo {
      let specs = lock(&self.shared.specs).clone();
      let id_lists = lock(&self.shared.id_lists).clone();
      let chosen = lock(&self.shared.chosen).clone();
      let state = match &*lock(&self.state) {
         Lifecycle::Unsupported { requested } => PluginState::Unsupported { requested: *requested },
         Lifecycle::Off => PluginState::Off,
         Lifecycle::Failed(error) => PluginState::Failed(error.clone()),
         _ => PluginState::On,
      };
      PluginInfo {
         name: self.shared.name.clone(),
         state,
         installed: true,
         header: self.header.clone(),
         settings: specs
            .iter()
            .map(|spec| {
               let mut setting = imports::setting_of(spec, chosen.get(&spec.key));
               if matches!(setting.control, crate::Control::Text(_)) {
                  setting.ids = id_lists.get(&spec.key).copied();
               }
               setting
            })
            .collect::<Vec<Setting>>(),
         permissions: self.shared.permissions.declared(),
      }
   }
}

#[derive(Default)]
pub struct Choices {
   pub(super) enabled: Option<bool>,
   chosen:             BTreeMap<String, Chosen>,
}

#[derive(Default, serde::Deserialize)]
struct SavedChoices {
   #[serde(default)]
   disabled: BTreeSet<String>,
   #[serde(default)]
   enabled:  BTreeSet<String>,
   #[serde(default)]
   settings: BTreeMap<String, BTreeMap<String, Chosen>>,
}

impl SavedChoices {
   fn read(path: &Path) -> Result<Self, String> {
      match std::fs::read(path) {
         Ok(bytes) => {
            Ok(serde_json::from_slice(&bytes).unwrap_or_else(|err| {
               log::warn!(
                  "wasm: {} does not parse, plugins get their defaults: {err}",
                  path.display()
               );
               Self::default()
            }))
         },
         Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
         Err(err) => Err(format!("{}: {err}", path.display())),
      }
   }

   fn toggled(&self, name: &str) -> Option<bool> {
      if self.disabled.contains(name) {
         Some(false)
      } else if self.enabled.contains(name) {
         Some(true)
      } else {
         None
      }
   }

   fn take(&mut self, name: &str) -> Choices {
      Choices {
         enabled: if crate::safe_mode() {
            Some(false)
         } else {
            self.toggled(name)
         },
         chosen:  self.settings.remove(name).unwrap_or_default(),
      }
   }
}

pub fn choices(path: &Path, name: &str) -> Result<Choices, WasmError> {
   SavedChoices::read(path)
      .map(|mut saved| saved.take(name))
      .map_err(|message| {
         WasmError::Start {
            name: name.to_owned(),
            message,
         }
      })
}

pub fn grants_of(name: &str, bytes: &[u8]) -> Result<Permissions, WasmError> {
   let broken = |err: wasmparser::BinaryReaderError| {
      WasmError::Compile {
         name:    name.to_owned(),
         message: err.to_string(),
      }
   };
   let mut grants = BTreeSet::new();
   let mut depth = 0_usize;
   for payload in wasmparser::Parser::new(0).parse_all(bytes) {
      let imports = match payload.map_err(broken)? {
         wasmparser::Payload::ModuleSection { .. }
         | wasmparser::Payload::ComponentSection { .. } => {
            depth += 1;
            continue;
         },
         wasmparser::Payload::End(_) => {
            depth = depth.saturating_sub(1);
            continue;
         },
         wasmparser::Payload::ComponentImportSection(imports) if depth == 0 => imports,
         _ => continue,
      };
      for import in imports {
         let import = import.map_err(broken)?;
         if !matches!(import.ty, wasmparser::ComponentTypeRef::Instance(_)) {
            continue;
         }
         let interface = import
            .name
            .name
            .strip_prefix("velacord:plugin/")
            .and_then(|rest| rest.split('@').next());
         if let Some((_, grant)) =
            interface.and_then(|interface| GRANTED.iter().find(|(known, _)| *known == interface))
         {
            grants.extend(*grant);
         }
      }
   }
   Ok(Permissions::Declared(grants))
}

#[must_use]
pub fn version_of(bytes: &[u8]) -> Option<String> {
   manifest(bytes)?.version
}

fn vet(name: &str, bytes: &[u8]) -> Result<Manifest, WasmError> {
   let manifest = manifest(bytes).ok_or_else(|| {
      WasmError::Manifest {
         name: name.to_owned(),
      }
   })?;
   if manifest.platform.supported()
      && let Some(min) = &manifest.min_velacord
      && crate::update::outdated(min)
   {
      return Err(WasmError::TooOld {
         name: name.to_owned(),
         min:  min.clone(),
      });
   }
   Ok(manifest)
}

pub(crate) fn min_velacord(bytes: &[u8]) -> Option<String> {
   manifest(bytes)?.min_velacord
}

fn manifest(bytes: &[u8]) -> Option<Manifest> {
   wasmparser::Parser::new(0)
      .parse_all(bytes)
      .find_map(|payload| {
         match payload.ok()? {
            wasmparser::Payload::CustomSection(section) if section.name() == "velacord:manifest" => {
               Some(section.data())
            },
            _ => None,
         }
      })
      .and_then(|data| serde_json::from_slice(data).ok())
}

#[cfg(test)]
mod platform_tests {
   use super::*;

   #[test]
   fn reads_every_plugin_file_once_under_its_name() {
      let dir = std::env::temp_dir().join(format!("velacord-read-{}", std::process::id()));
      std::fs::create_dir_all(&dir).unwrap();
      for number in 0..37 {
         std::fs::write(dir.join(format!("plugin-{number}.wasm")), [number]).unwrap();
      }
      std::fs::write(dir.join("notes.txt"), "no plugin").unwrap();
      let found = read_plugins(&dir);
      assert_eq!(found.len(), 37);
      let found = found.into_iter().collect::<BTreeMap<_, _>>();
      for number in 0..37 {
         let found = found[&format!("plugin-{number}")].as_ref().unwrap();
         assert_eq!(found.print, Print::of(&[number]));
         assert_eq!(found.size, 1);
      }
      std::fs::remove_dir_all(&dir).unwrap();
      assert!(read_plugins(&dir).is_empty());
   }

   #[test]
   fn foreign_component_stays_listed_without_a_session() {
      let section = b"\x11velacord:manifest{\"platform\":\"unknown\", \"enabled\":false}";
      let mut bytes = b"\0asm\x0d\0\x01\0\0".to_vec();
      bytes.push(u8::try_from(section.len()).unwrap());
      bytes.extend(section);
      let dir = std::env::temp_dir().join("velacord-platform-test");
      let host = start(&dir).unwrap();
      let name = "unsupported-fixture";
      let checked = host.check(name, &bytes).unwrap();
      let choices = Choices { enabled: Some(true), ..Choices::default() };
      assert!(!host.load_checked(name, choices, checked, dir.join("storage.json")));
      assert!(matches!(host.set_enabled(name, true), Err(crate::ToggleError::Unsupported)));
      host.reload(name);
      assert_eq!(host.runs(name, &bytes), Some(true));
      assert_eq!(host.runs(name, b"other"), Some(false));
      assert_eq!(host.code_crc(name), Some(crc32fast::hash(&bytes)));
      assert_eq!(host.code_sha256(name), Some(crate::repos::sha256(&bytes)));
      assert!(host.file_of(name, &Print::of(&bytes)).is_err());
      let plugin = host.plugin(name).unwrap();
      assert!(!plugin.info().state.is_on());
      assert!(!plugin.info().state.supported());
      assert!(plugin.session().is_none());
      assert!(host.toggled().0.iter().any(|enabled| enabled == name));
      host.unload(name);
   }
}
