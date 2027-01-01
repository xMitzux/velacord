mod choices;
mod code;
mod exports;
mod found;
mod manifest;
mod plugin;

use std::{
   borrow::Cow,
   collections::BTreeMap,
   fmt::Display,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Arc,
      Mutex,
      OnceLock,
      atomic::Ordering,
   },
   time::{
      Duration,
      Instant,
   },
};

use choices::Saved;
pub use choices::{
   Choices,
   choices,
};
use code::{
   Bytes,
   Compiler,
   Print,
   Wanted,
};
pub use exports::Exports;
use found::Found;
use manifest::Manifest;
pub(crate) use manifest::min_velacord;
pub use manifest::{
   rights_in,
   version_in,
};
pub(crate) use plugin::Plugin;
use plugin::{
   Attempt,
   First,
};
use wasmtime::component::InstancePre;

use super::{
   Guest,
   Shared,
   lock,
   options::value_of,
   session::{
      self,
      Call,
      Clock,
      Live,
      Session,
   },
};
use crate::{
   Chosen,
   PluginFacts,
   SwitchTrouble,
   lists::DmEvent,
   permissions::Permissions,
   theme_in_use::Theme,
};

const STARTING_MAY_TAKE: Duration = Duration::from_secs(5);

#[must_use]
pub(crate) fn starts(home: &Path, name: &str) -> bool {
   let present = home.join("plugins").join(format!("{name}.wasm")).is_file();
   present
      && Saved::read(&home.join("plugins.json"))
         .is_ok_and(|saved| saved.enabled(name) != Some(false))
}

#[derive(Debug, flub::Error)]
pub enum WasmError {
   #[error("plugins aren't running")]
   NotStarted,
   #[error("{0}: made for an older Velacord, it needs a new version")]
   Outdated(String),
   #[error("{name}: {why}")]
   Plugin { name: String, why: String },
}

impl WasmError {
   fn of(name: &str, why: impl ToString) -> Self {
      Self::Plugin {
         name: name.to_owned(),
         why:  why.to_string(),
      }
   }

   fn not_compiled(name: &str, why: impl Display) -> Self {
      Self::of(name, format!("wasmtime can't build this: {why}"))
   }
}

enum Code {
   Linked(InstancePre<Guest>),
   Unlinked,
   Foreign,
}

pub(crate) struct Checked {
   print:       Print,
   manifest:    Manifest,
   permissions: Permissions,
   code:        Code,
}

type Shelf<T> = Mutex<BTreeMap<String, Arc<T>>>;

pub struct Host {
   compiler: Compiler,
   clock:    Clock,
   plugins:  Shelf<Plugin>,
   shipped:  Shelf<[u8]>,
   outdated: Mutex<BTreeMap<String, bool>>,
}

static HOST: OnceLock<Host> = OnceLock::new();

#[must_use]
pub fn host() -> Option<&'static Host> {
   HOST.get()
}

pub fn start(home: &Path) -> Result<&'static Host, WasmError> {
   let start = || Host::new(home).map(|host| HOST.get_or_init(|| host));
   host().map_or_else(start, Ok)
}

type AllFound = BTreeMap<String, std::io::Result<Found>>;

fn add_installed(found: &mut AllFound, installed: Vec<(String, std::io::Result<Found>)>) {
   let is_outdated = |found: &std::io::Result<Found>| found.as_ref().is_ok_and(Found::is_outdated);
   for (name, file) in installed {
      let shipped = found
         .get(&name)
         .is_some_and(|shipped| !is_outdated(shipped));
      if shipped && is_outdated(&file) {
         log::info!("wasm: the installed {name} is for an older Velacord, using the shipped one");
      } else {
         found.insert(name, file);
      }
   }
}

fn set_aside(found: &mut AllFound, saved: Option<&Saved>) -> BTreeMap<String, bool> {
   let outdated = |_: &String, found: &mut std::io::Result<Found>| {
      found.as_ref().is_ok_and(|found| found.is_outdated())
   };
   let outdated = found.extract_if(.., outdated);
   let wanted = outdated.map(|(name, found)| {
      let chosen = saved.and_then(|saved| saved.enabled(&name));
      let manifest = found.ok().and_then(|found| found.manifest.ok());
      let wanted =
         manifest.is_some_and(|manifest| manifest.platform.supported() && manifest.wanted(chosen));
      (name, wanted)
   });
   wanted.collect()
}

fn valid(name: &str, bytes: &[u8]) -> Result<(), WasmError> {
   let broken = |why: String| WasmError::not_compiled(name, why);
   if !wasmparser::Parser::is_component(bytes) {
      return Err(broken("this isn't a WebAssembly component".to_owned()));
   }
   let checked = wasmparser::Validator::new().validate_all(bytes);
   checked.map(drop).map_err(|err| broken(err.to_string()))
}

fn starting<'found>(found: &'found AllFound, saved: &Saved) -> Vec<Wanted<'found>> {
   let wanted = found.iter().filter_map(|(name, found)| {
      let found = found.as_ref().ok()?;
      let manifest = found.manifest.as_ref().ok()?;
      let starts = manifest.platform.supported() && manifest.wanted(saved.enabled(name));
      starts.then_some(Wanted {
         name,
         print: found.print,
         size: found.size,
         file: found.file.as_deref(),
      })
   });
   wanted.collect()
}

impl Host {
   fn new(home: &Path) -> Result<Self, WasmError> {
      let no_thread = |err| WasmError::of("threads", err);
      let compiler = Compiler::new(home)?;
      let clock = Clock::start(compiler.engine.clone()).map_err(no_thread)?;
      session::begin_login().map_err(no_thread)?;
      Ok(Self {
         compiler,
         clock,
         plugins: Mutex::default(),
         shipped: Mutex::default(),
         outdated: Mutex::default(),
      })
   }

   pub(super) const fn clock(&self) -> &Clock {
      &self.clock
   }

   fn plugin(&self, name: &str) -> Option<Arc<Plugin>> {
      lock(&self.plugins).get(name).cloned()
   }

   fn sessions(&self) -> Vec<Arc<Session>> {
      let plugins = lock(&self.plugins).values().cloned().collect::<Vec<_>>();
      plugins
         .iter()
         .filter_map(|plugin| plugin.session())
         .collect()
   }

   fn bytes_again(&self, name: &str, print: &Print, file: Option<&Path>) -> Bytes<'static> {
      let unchanged = |bytes: &Vec<u8>| Print::of(bytes) == *print;
      let installed = file
         .and_then(|file| std::fs::read(file).ok())
         .map(crate::seal::open);
      let bytes = installed.filter(unchanged).or_else(|| {
         self
            .bundled(name)
            .map(|shipped| shipped.to_vec())
            .filter(unchanged)
      });
      bytes.map(Cow::Owned).ok_or_else(|| {
         WasmError::of(
            name,
            "its file is gone or was changed. Restart Discord, or install it again from the \
             plugin catalog",
         )
      })
   }

   pub(crate) fn check(
      &self,
      name: &str,
      bytes: &[u8],
      choices: &Choices,
   ) -> Result<Checked, WasmError> {
      let manifest = Manifest::checked(name, bytes)?;
      let permissions = rights_in(name, bytes)?;
      let print = Print::of(bytes);
      let stays_off = manifest.platform.supported() && !manifest.wanted(choices.enabled);
      if stays_off && self.is_outdated(name) {
         valid(name, bytes)?;
         return Ok(Checked {
            print,
            manifest,
            permissions,
            code: Code::Unlinked,
         });
      }
      self.check_code(name, print, manifest, || Ok(Cow::Borrowed(bytes)))
   }

   pub(crate) fn compile_new(&self, plugins: &[(&str, Vec<u8>)], file_of_choices: &Path) {
      let Ok(saved) = Saved::read(file_of_choices) else {
         return;
      };
      let new = plugins
         .iter()
         .map(|(name, bytes)| ((*name).to_owned(), Ok(Found::new(name, bytes, None))))
         .collect::<AllFound>();
      let bytes = plugins
         .iter()
         .map(|(name, bytes)| (*name, &**bytes))
         .collect::<BTreeMap<_, _>>();
      let wanted = starting(&new, &saved);
      self.compiler.compile_ahead(wanted, |plugin| {
         let bytes = bytes.get(plugin.name).copied();
         bytes
            .map(Cow::Borrowed)
            .ok_or_else(|| WasmError::of(plugin.name, "no code"))
      });
   }

   fn check_code<'bytes>(
      &self,
      name: &str,
      print: Print,
      manifest: Manifest,
      bytes: impl FnOnce() -> Bytes<'bytes>,
   ) -> Result<Checked, WasmError> {
      let (code, permissions) = if manifest.platform.supported() {
         let (code, grants) = self.compiler.link(name, &print, bytes)?;
         (Code::Linked(code), Permissions(grants))
      } else {
         let bytes = bytes()?;
         valid(name, &bytes)?;
         (Code::Foreign, rights_in(name, &bytes)?)
      };
      Ok(Checked {
         print,
         manifest,
         permissions,
         code,
      })
   }

   pub fn load(
      &'static self,
      name: &str,
      choices: Choices,
      bytes: Vec<u8>,
   ) -> Result<bool, WasmError> {
      let found = Found::new(name, &bytes, None);
      self.load_found(name, found, choices, |_| Ok(Cow::Owned(bytes)))
   }

   fn load_found<'bytes>(
      &'static self,
      name: &str,
      found: Found,
      choices: Choices,
      bytes: impl FnOnce(Option<PathBuf>) -> Bytes<'bytes>,
   ) -> Result<bool, WasmError> {
      let state = crate::state().ok_or(WasmError::NotStarted)?;
      let manifest = found.manifest?;
      let permissions = found.grants?;
      let checked = if manifest.platform.supported() && !manifest.wanted(choices.enabled) {
         Checked {
            print: found.print,
            manifest,
            permissions,
            code: Code::Unlinked,
         }
      } else {
         self.check_code(name, found.print, manifest, || bytes(found.file))?
      };
      Ok(self.load_after_check(name, choices, checked, state.file_in_storage(name)))
   }

   pub(crate) fn load_after_check(
      &'static self,
      name: &str,
      choices: Choices,
      checked: Checked,
      storage: PathBuf,
   ) -> bool {
      let wanted = checked.manifest.wanted(choices.enabled);
      let first = match checked.code {
         Code::Foreign => First::Foreign,
         Code::Linked(_) | Code::Unlinked if wanted => First::Starts,
         Code::Linked(_) | Code::Unlinked => First::Off,
      };
      let shared = Shared::new(name, checked.permissions, choices.chosen, storage);
      let (plugin, attempt) = Plugin::new(
         shared,
         checked.print,
         checked.manifest.header(),
         first,
         wanted,
      );
      let plugin = Arc::new(plugin);
      lock(&self.outdated).remove(name);
      let before = lock(&self.plugins).insert(name.to_owned(), Arc::clone(&plugin));
      if let Some(before) = before {
         before.stop();
      }
      match checked.code {
         Code::Linked(code) if wanted => {
            self.boot(&plugin, &code, attempt);
            true
         },
         Code::Linked(_) | Code::Unlinked | Code::Foreign => false,
      }
   }

   fn boot(&self, plugin: &Arc<Plugin>, code: &InstancePre<Guest>, attempt: Attempt) {
      let session = Session::new(Arc::clone(&plugin.shared), Arc::downgrade(plugin));
      let session = Arc::new(session);
      let guest = Guest::new(&plugin.shared, &session);
      let mut store = session::store(&self.compiler.engine, guest);
      let exports = session::within(&mut store, &self.clock, STARTING_MAY_TAKE, |store| {
         futures::executor::block_on(code.instantiate_async(&mut *store))
            .and_then(|instance| Exports::load(store, code, &instance))
      });
      let exports = match exports {
         Ok(exports) => Arc::new(exports),
         Err(err) => {
            plugin.did_not_start(attempt, format!("{err:#}"));
            return;
         },
      };
      store.data_mut().exports = Some(Arc::clone(&exports));
      if plugin.started(attempt, &session, Live { store, exports }) {
         session.run(Call::Start);
      }
   }

   fn code_again(&self, plugin: &Plugin) -> Result<InstancePre<Guest>, WasmError> {
      let (name, print) = (&plugin.shared.name, &plugin.print);
      let file =
         crate::state().map(|state| state.folder_for_plugins().join(format!("{name}.wasm")));
      let bytes = || self.bytes_again(name, print, file.as_deref());
      let (code, grants) = self.compiler.link(name, print, bytes)?;
      if plugin.shared.permissions.0 != grants {
         return Err(WasmError::of(
            name,
            "what it asks for and what its code uses don't match",
         ));
      }
      Ok(code)
   }

   fn start_again(&self, plugin: &Arc<Plugin>, attempt: Attempt) {
      match self.code_again(plugin) {
         Ok(code) => self.boot(plugin, &code, attempt),
         Err(err) => plugin.did_not_start(attempt, err.to_string()),
      }
   }

   pub fn set_enabled(&self, name: &str, enabled: bool) -> Result<(), SwitchTrouble> {
      let plugin = self.plugin(name).ok_or(SwitchTrouble::Missing)?;
      if !plugin.header.platform.supported() {
         return Err(SwitchTrouble::Unsupported);
      }
      if enabled {
         if let Some(attempt) = plugin.turn_on() {
            plugin.shared.starts(true);
            self.start_again(&plugin, attempt);
         }
      } else {
         plugin.let_tidy_up();
         plugin.stop();
      }
      Ok(())
   }

   pub fn reload(&self, name: &str) {
      if let Some(plugin) = self.plugin(name)
         && let Some(attempt) = plugin.start_over()
      {
         plugin.shared.starts(false);
         self.start_again(&plugin, attempt);
      }
   }

   pub fn unload(&self, name: &str) {
      let removed = lock(&self.plugins).remove(name);
      if let Some(plugin) = removed {
         plugin.stop();
      }
   }

   pub fn let_tidy_up(&self, name: &str) {
      if let Some(plugin) = self.plugin(name) {
         plugin.let_tidy_up();
      }
   }

   #[must_use]
   pub fn outdated(&self) -> BTreeMap<String, bool> {
      lock(&self.outdated).clone()
   }

   #[must_use]
   pub fn is_outdated(&self, name: &str) -> bool {
      lock(&self.outdated).contains_key(name)
   }

   fn compile_ahead(&self, found: &AllFound, saved: &Saved) {
      let read = |plugin: &Wanted<'_>| self.bytes_again(plugin.name, &plugin.print, plugin.file);
      self.compiler.compile_ahead(starting(found, saved), read);
   }

   pub fn load_present(
      &'static self,
      folder: &Path,
      file_of_choices: &Path,
      shipped: BTreeMap<String, Vec<u8>>,
   ) -> Vec<String> {
      let began = Instant::now();
      let mut found = BTreeMap::new();
      for (name, bytes) in shipped {
         found.insert(name.clone(), Ok(Found::new(&name, &bytes, None)));
         lock(&self.shipped).insert(name, bytes.into());
      }
      add_installed(&mut found, found::in_folder(folder));
      let mut saved = Saved::read(file_of_choices);
      let outdated = set_aside(&mut found, saved.as_ref().ok());
      if !outdated.is_empty() {
         let names = outdated.keys().map(String::as_str).collect::<Vec<_>>();
         log::warn!(
            "wasm: {} plugins are for an older Velacord and need their new version: {}",
            names.len(),
            names.join(", ")
         );
      }
      *lock(&self.outdated) = outdated;
      let count = found.len();
      let read_after = began.elapsed();
      if let Ok(saved) = &saved {
         self.compile_ahead(&found, saved);
      }
      let readable = found.values().flatten();
      self.compiler.sweep(
         readable
            .map(|found| self.compiler.cached_at(&found.print))
            .collect(),
      );
      let compiled_after = began.elapsed();
      let mut started = Vec::new();
      for (name, found) in found {
         match self.load_single(&name, found, &mut saved) {
            Ok(true) => started.push(name),
            Ok(false) => {},
            Err(err) => log::error!("{err}, the others still load"),
         }
      }
      log::info!(
         "wasm: {count} plugins read in {read_after:?}, compiled in {:?}, {} started in {:?}",
         compiled_after.saturating_sub(read_after),
         started.len(),
         began.elapsed().saturating_sub(compiled_after)
      );
      started
   }

   fn load_single(
      &'static self,
      name: &str,
      found: std::io::Result<Found>,
      saved: &mut Result<Saved, String>,
   ) -> Result<bool, WasmError> {
      let found = found.map_err(|err| WasmError::of(name, err))?;
      let choices = match saved {
         Ok(saved) => saved.take(name),
         Err(why) => return Err(WasmError::of(name, why)),
      };
      let print = found.print;
      self.load_found(name, found, choices, |file| {
         self.bytes_again(name, &print, file.as_deref())
      })
   }

   #[must_use]
   pub fn owns(&self, name: &str) -> bool {
      lock(&self.plugins).contains_key(name)
   }

   #[must_use]
   pub fn info(&self, name: &str) -> Option<PluginFacts> {
      Some(self.plugin(name)?.info())
   }

   #[must_use]
   pub fn plugins(&self) -> Vec<PluginFacts> {
      lock(&self.plugins)
         .values()
         .map(|plugin| plugin.info())
         .collect()
   }

   #[must_use]
   pub fn bundled(&self, name: &str) -> Option<Arc<[u8]>> {
      lock(&self.shipped).get(name).cloned()
   }

   #[must_use]
   pub fn crc_of_code(&self, name: &str) -> Option<u32> {
      Some(self.plugin(name)?.print.crc)
   }

   #[must_use]
   pub fn sha256_of_code(&self, name: &str) -> Option<String> {
      Some(self.plugin(name)?.print.sha256())
   }

   #[must_use]
   pub fn runs(&self, name: &str, bytes: &[u8]) -> Option<bool> {
      Some(self.plugin(name)?.print == Print::of(bytes))
   }

   #[must_use]
   pub fn memory_peak(&self, name: &str) -> Option<usize> {
      let peak = self
         .plugin(name)?
         .shared
         .memory_peak
         .load(Ordering::Relaxed);
      (peak != 0).then_some(peak)
   }

   #[must_use]
   pub fn permissions(&self, name: &str) -> Option<Arc<Permissions>> {
      Some(Arc::clone(&self.plugin(name)?.shared.permissions))
   }

   #[must_use]
   pub fn toggled(&self) -> (Vec<String>, Vec<String>) {
      let (mut enabled, mut disabled) = (Vec::new(), Vec::new());
      for (name, plugin) in &*lock(&self.plugins) {
         let wanted = plugin.wanted();
         if wanted == plugin.header.default_off {
            let list = if wanted { &mut enabled } else { &mut disabled };
            list.push(name.clone());
         }
      }
      (enabled, disabled)
   }

   #[must_use]
   pub fn chosen(&self) -> BTreeMap<String, BTreeMap<String, Chosen>> {
      let plugins = lock(&self.plugins);
      let chosen = plugins.iter().filter_map(|(name, plugin)| {
         let chosen = lock(&plugin.shared.chosen);
         (!chosen.is_empty()).then(|| (name.clone(), chosen.clone()))
      });
      chosen.collect()
   }

   pub fn set_setting(&self, name: &str, key: &str, value: Chosen) {
      let Some(plugin) = self.plugin(name) else {
         return;
      };
      let (key, told) = (key.to_owned(), value_of(&value));
      lock(&plugin.shared.chosen).insert(key.clone(), value);
      if let Some(session) = plugin.session() {
         session.run(Call::OptionChanged { key, value: told });
      }
   }

   pub fn press(&self, name: &str, key: &str) {
      if let Some(session) = self.plugin(name).and_then(|plugin| plugin.session()) {
         session.run(Call::OptionPressed(key.to_owned()));
      }
   }

   pub fn other_account(&self, user: u64) {
      for session in self.sessions() {
         session.run(Call::Account(user));
      }
   }

   pub fn theme_changed(&self, theme: &Theme) {
      for session in self.sessions() {
         session.run(Call::Theme(theme.into()));
      }
   }

   pub fn dm_event(&self, event: DmEvent) {
      for session in self.sessions() {
         session.run(Call::DmList(event));
      }
   }
}

#[cfg(test)]
mod tests {
   use super::{
      manifest::tests::{
         importing,
         plugin_with,
      },
      *,
   };

   #[test]
   fn a_plugin_for_another_system_is_listed_but_never_runs() {
      let home = std::env::temp_dir().join("velacord-host-test");
      let host = start(&home).unwrap();
      let bytes = plugin_with(r#"{"platform":"toaster","enabled":false}"#);
      let (name, choices) = ("for-a-toaster", Choices {
         enabled: Some(true),
         ..Choices::default()
      });
      let checked = host.check(name, &bytes, &choices).unwrap();
      assert!(!host.load_after_check(name, choices, checked, home.join("toaster.json")));
      host.reload(name);
      assert!(matches!(
         host.set_enabled(name, true),
         Err(SwitchTrouble::Unsupported)
      ));
      let plugin = host.plugin(name).unwrap();
      assert!(plugin.session().is_none());
      let state = plugin.info().state;
      assert!(!state.is_on() && !state.supported());
      assert!(
         host.toggled().0.contains(&name.to_owned()),
         "it stays wanted for the other computer"
      );
      assert_eq!(
         [bytes.as_slice(), b"x"].map(|code| host.runs(name, code)),
         [Some(true), Some(false)]
      );
      assert_eq!(
         host.sha256_of_code(name),
         Some(crate::repos::sha256(&bytes))
      );
      assert_eq!(host.crc_of_code(name), Some(crc32fast::hash(&bytes)));
      assert!(host.bytes_again(name, &Print::of(&bytes), None).is_err());
      host.unload(name);
      assert!(!host.owns(name));
   }

   #[test]
   fn a_shipped_plugin_wins_against_an_installed_one_for_the_old_interface() {
      let (old, new) = ("velacord:plugin/log@0.1.0", "velacord:api/app@1.0.0");
      let found = |import: &str, version: &str| {
         let bytes = importing(import, &format!(r#"{{"version":"{version}"}}"#));
         Ok(Found::new("any", &bytes, None))
      };
      let mut all = BTreeMap::from([
         ("both-old".to_owned(), found(old, "shipped")),
         ("installed-new".to_owned(), found(new, "shipped")),
         ("installed-old".to_owned(), found(new, "shipped")),
      ]);
      add_installed(&mut all, vec![
         ("both-old".to_owned(), found(old, "installed")),
         ("installed-new".to_owned(), found(new, "installed")),
         ("installed-old".to_owned(), found(old, "installed")),
         ("only-old".to_owned(), found(old, "installed")),
      ]);
      let kept = all.into_iter().map(|(name, found)| {
         let found = found.unwrap();
         let outdated = found.is_outdated();
         let version = found.manifest.unwrap().header().version.unwrap();
         (name, version, outdated)
      });
      let kept = kept.collect::<Vec<_>>();
      let kept = kept
         .iter()
         .map(|(name, version, old)| (&**name, &**version, *old));
      assert_eq!(kept.collect::<Vec<_>>(), [
         ("both-old", "installed", true),
         ("installed-new", "installed", false),
         ("installed-old", "shipped", false),
         ("only-old", "installed", true),
      ]);
   }

   #[test]
   fn outdated_plugins_are_set_aside_with_what_the_user_chose() {
      let found =
         |import: &str, manifest: &str| Ok(Found::new("any", &importing(import, manifest), None));
      let old = |manifest: &str| found("velacord:plugin/log@0.1.0", manifest);
      let mut all = BTreeMap::from([
         ("by-default".to_owned(), old("{}")),
         ("chosen".to_owned(), old(r#"{"enabled":false}"#)),
         ("elsewhere".to_owned(), old(r#"{"platform":"toaster"}"#)),
         ("new".to_owned(), found("velacord:api/app@1.0.0", "{}")),
         ("off".to_owned(), old(r#"{"enabled":false}"#)),
         ("switched-off".to_owned(), old("{}")),
      ]);
      let file = std::env::temp_dir().join(format!("velacord-aside-{}", std::process::id()));
      let text = r#"{"enabled":["chosen","elsewhere"],"disabled":["switched-off"]}"#;
      std::fs::write(&file, text).unwrap();
      let saved = Saved::read(&file).unwrap();
      std::fs::remove_file(&file).unwrap();
      let outdated = set_aside(&mut all, Some(&saved));
      assert_eq!(all.into_keys().collect::<Vec<_>>(), ["new"]);
      let outdated = outdated.iter().map(|(name, wanted)| (&**name, *wanted));
      assert_eq!(outdated.collect::<Vec<_>>(), [
         ("by-default", true),
         ("chosen", true),
         ("elsewhere", false),
         ("off", false),
         ("switched-off", false),
      ]);
   }

   #[test]
   fn the_new_version_of_an_outdated_plugin_that_is_off_is_not_compiled() {
      let home = std::env::temp_dir().join("velacord-host-test");
      let host = start(&home).unwrap();
      let (name, off) = ("renewed", Choices::default());
      let bytes = plugin_with(r#"{"enabled":false}"#);
      assert!(host.check(name, &bytes, &off).is_err());
      lock(&host.outdated).insert(name.to_owned(), false);
      let checked = host.check(name, &bytes, &off).unwrap();
      assert!(matches!(checked.code, Code::Unlinked));
      let on = Choices {
         enabled: Some(true),
         ..Choices::default()
      };
      assert!(host.check(name, &bytes, &on).is_err());
      assert!(!host.load_after_check(name, off, checked, home.join("renewed.json")));
      assert!(host.owns(name) && !host.is_outdated(name));
      host.unload(name);
   }

   #[test]
   fn code_that_is_no_plugin_is_refused() {
      let host = start(&std::env::temp_dir().join("velacord-host-test")).unwrap();
      let Err(refused) = host.check("junk", b"junk", &Choices::default()) else {
         panic!("junk was taken");
      };
      assert_eq!(
         refused.to_string(),
         "junk: its velacord:manifest can't be read as JSON"
      );
      let empty = plugin_with("{}");
      let Err(err) = host.check("empty", &empty, &Choices::default()).map(drop) else {
         panic!("an empty plugin has nothing to start");
      };
      assert!(err.to_string().starts_with("empty: "), "{err}");
      assert!(matches!(
         host.set_enabled("nobody", true),
         Err(SwitchTrouble::Missing)
      ));
   }
}
