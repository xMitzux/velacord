use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   ffi::{
      CStr,
      CString,
      c_void,
   },
   fs,
   mem,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      Once,
   },
   thread,
};

use super::{
   EARLY_HOME,
   abi::{
      Api,
      Call,
   },
   consent::{
      self,
      Consent,
   },
   drawing::{
      self,
      Behind,
   },
   os::{
      Module,
      file_name,
   },
   places,
};
use crate::{
   ChoiceSpec,
   atomic_file,
   repos::sha256 as digest,
   shared::held,
};

type Start = unsafe extern "C" fn(api: *const Api) -> i32;
type Unload = unsafe extern "C" fn();

const FOLDER: &str = "native";
const EARLY: &CStr = c"velacord_native_early";
const INIT: &CStr = c"velacord_native_init";
const UNLOAD: &CStr = c"velacord_native_unload";

#[cfg(inline_hooks)]
type Hook = phoenix_hook::Inline;
#[cfg(not(inline_hooks))]
type Hook = ();

pub(super) struct Library {
   owner:             String,
   sha256:            String,
   module:            Module,
   live:              bool,
   awaits_plugin:     bool,
   hooks:             Vec<(usize, Hook)>,
   pub(super) behind: Behind,
}

impl Library {
   fn is(&self, owner: &str, sha256: &str) -> bool {
      self.owner == owner && self.sha256 == sha256
   }
}

struct Libraries {
   all:         Vec<Library>,
   unloads:     BTreeMap<String, u64>,
   ran_before:  BTreeMap<String, BTreeSet<String>>,
   began_early: BTreeSet<String>,
}

static LIBRARIES: Mutex<Libraries> = Mutex::new(Libraries {
   all:         Vec::new(),
   unloads:     BTreeMap::new(),
   ran_before:  BTreeMap::new(),
   began_early: BTreeSet::new(),
});

impl Libraries {
   fn live(&self) -> impl Iterator<Item = (usize, &Library)> {
      self
         .all
         .iter()
         .enumerate()
         .filter(|(_, library)| library.live)
   }

   fn unloads_of(&self, owner: &str) -> u64 {
      self.unloads.get(owner).copied().unwrap_or_default()
   }
}

fn live_where(wanted: impl Fn(&Library) -> bool) -> Vec<usize> {
   let libraries = held(&LIBRARIES);
   let live = libraries.live().filter(|(_, library)| wanted(library));
   live.map(|(id, _)| id).collect()
}

pub(super) fn with_live_list<T>(
   run: impl FnOnce(&mut dyn Iterator<Item = (usize, &Library)>) -> T,
) -> T {
   run(&mut held(&LIBRARIES).live())
}

pub(super) fn with_live<T>(id: usize, run: impl FnOnce(&mut Library) -> T) -> Option<T> {
   let mut libraries = held(&LIBRARIES);
   libraries
      .all
      .get_mut(id)
      .filter(|library| library.live)
      .map(run)
}

pub(super) fn is_live(id: usize) -> bool {
   with_live(id, |_| ()).is_some()
}

pub(super) fn owner(id: usize) -> String {
   let libraries = held(&LIBRARIES);
   libraries
      .all
      .get(id)
      .map(|library| library.owner.clone())
      .unwrap_or_default()
}

pub(super) fn placed(id: usize) -> Option<places::Library> {
   with_live(id, |library| {
      places::Library {
         owner:  library.owner.clone(),
         sha256: library.sha256.clone(),
      }
   })
}

fn add(owner: &str, sha256: &str, module: Module, awaits_plugin: bool) -> usize {
   let mut libraries = held(&LIBRARIES);
   libraries.all.push(Library {
      owner: owner.to_owned(),
      sha256: sha256.to_owned(),
      module,
      live: true,
      awaits_plugin,
      hooks: Vec::new(),
      behind: Behind::default(),
   });
   libraries.all.len() - 1
}

fn retire(id: usize, tell: bool) {
   let retired = with_live(id, |library| {
      library.live = false;
      (library.module, mem::take(&mut library.hooks))
   });
   let Some((module, hooks)) = retired else {
      return;
   };
   drawing::stop(id);
   let unload = tell
      .then(|| unsafe { module.symbol::<Unload>(UNLOAD) })
      .flatten();
   if let Some(unload) = unload {
      unsafe { unload() };
   }
   for (target, hook) in hooks {
      detach(target, hook);
   }
   drawing::backdrop_changed();
}

unsafe fn start(id: usize, start: Start) -> i32 {
   let api = Api::of(id);
   unsafe { start(&raw const api) }
}

fn is_saved(file: &Path, sha256: &str) -> bool {
   fs::read(file).is_ok_and(|code| digest(&code) == sha256)
}

pub fn load_early(home: &Path) {
   let home = EARLY_HOME.get_or_init(|| home.to_owned());
   let plugins = Consent::read().plugins.into_iter();
   let ran_before: BTreeMap<_, _> = plugins
      .map(|(name, plugin)| (name, plugin.running))
      .collect();
   let all = ran_before
      .iter()
      .flat_map(|(owner, libraries)| libraries.iter().map(move |sha256| (owner, sha256)));
   for (owner, sha256) in all {
      let file = home.join(FOLDER).join(file_name(sha256));
      if !is_saved(&file, sha256) {
         log::warn!("[{owner}] {} is missing or changed", file.display());
         continue;
      }
      if let Err(problem) = unsafe { start_early(owner, sha256, &file) } {
         log::error!("[{owner}] {problem}");
      }
   }
   held(&LIBRARIES).ran_before = ran_before;
}

unsafe fn start_early(owner: &str, sha256: &str, file: &Path) -> Result<(), String> {
   let module = unsafe { Module::open(file) }?;
   let Some(early) = (unsafe { module.symbol(EARLY) }) else {
      return Ok(());
   };
   let id = add(owner, sha256, module, true);
   let status = unsafe { start(id, early) };
   if status != 0 {
      retire(id, false);
      return Err(format!("velacord_native_early returned {status}"));
   }
   held(&LIBRARIES).began_early.insert(sha256.to_owned());
   log::info!("[{owner}] started native library {} early", file.display());
   Ok(())
}

fn fetched(url: &str, sha256: &str) -> Result<PathBuf, String> {
   let state = crate::state().ok_or("the runtime is not running")?;
   let file = state.home.join(FOLDER).join(file_name(sha256));
   if is_saved(&file, sha256) {
      return Ok(file);
   }
   let code = crate::fetch::get(url).map_err(|error| error.to_string())?;
   let got = digest(&code);
   if got != sha256 {
      return Err(format!("{url} has SHA-256 {got}, not {sha256}"));
   }
   let written = atomic_file::replace(&file, &code);
   written.map_err(|error| format!("{}: {error}", file.display()))?;
   Ok(file)
}

fn claim_early(owner: &str, sha256: &str) -> Option<usize> {
   held(&LIBRARIES).all.iter_mut().position(|library| {
      let early = library.live && library.awaits_plugin && library.is(owner, sha256);
      library.awaits_plugin &= !early;
      early
   })
}

pub(crate) fn load(owner: &str, url: &str, sha256: &str) -> Result<usize, String> {
   let sha256 = &*sha256.to_ascii_lowercase();
   if sha256.len() != 64 || !sha256.bytes().all(|digit| digit.is_ascii_hexdigit()) {
      return Err("sha256 is 64 hex digits".to_owned());
   }
   if !url.starts_with("https://") {
      return Err("the URL must be https".to_owned());
   }
   if !consent::allows_library(owner, sha256) {
      return Err("the user hasn't allowed this library yet".to_owned());
   }
   let unloads = || held(&LIBRARIES).unloads_of(owner);
   let before = unloads();
   let file = fetched(url, sha256)?;
   let module = unsafe { Module::open(&file) }?;
   let init = unsafe { module.symbol(INIT) };
   let init = init.ok_or("the library exports no velacord_native_init")?;

   for id in live_where(|library| library.is(owner, sha256) && !library.awaits_plugin) {
      log::warn!("[{owner}] native library loaded again while live, unloading it first");
      retire(id, true);
   }
   let id = claim_early(owner, sha256);
   let id = id.unwrap_or_else(|| add(owner, sha256, module, false));
   let status = unsafe { start(id, init) };
   let problem = match status {
      0 if unloads() == before => None,
      0 => Some("the plugin unloaded while its library loaded".to_owned()),
      _ => Some(format!("velacord_native_init returned {status}")),
   };
   if let Some(problem) = problem {
      retire(id, false);
      return Err(problem);
   }
   log::info!("[{owner}] loaded native library {}", file.display());
   consent::note_running(owner, sha256);

   let libraries = held(&LIBRARIES);
   let before = libraries.ran_before.get(owner);
   let ran_before = before.is_some_and(|before| before.contains(sha256));
   let began_early = libraries.began_early.contains(sha256);
   drop(libraries);
   if !ran_before {
      let outdated = |library: &Library| library.awaits_plugin && library.owner == owner;
      for id in live_where(outdated) {
         retire(id, true);
      }
   }
   if !began_early && unsafe { module.symbol::<Start>(EARLY) }.is_some() {
      offer_restart(owner);
   }
   Ok(id)
}

fn offer_restart(owner: &str) {
   static OFFERED: Once = Once::new();

   let owner = crate::display::display_name(owner);
   let offer = move || {
      let Some(platform) = crate::platform() else {
         return;
      };
      let message = format!("{owner} finishes setting up after Discord restarts.");
      let options = [
         ChoiceSpec::new("Restart Now", false),
         ChoiceSpec::new("Later", false),
      ];
      let picked = platform.choose(Some("Restart Discord?"), Some(&message), &options);
      if matches!(picked, Ok(Some(0)))
         && let Err(error) = platform.restart()
      {
         log::error!("[{owner}] restart: {error:?}");
      }
   };
   OFFERED.call_once(|| {
      thread::spawn(offer);
   });
}

pub fn unload(owner: &str) {
   consent::note_stopped(owner);
   *held(&LIBRARIES)
      .unloads
      .entry(owner.to_owned())
      .or_default() += 1;
   for id in live_where(|library| library.owner == owner) {
      retire(id, true);
   }
}

pub(crate) fn call(
   owner: &str,
   library: u32,
   name: &str,
   arg: &[u8],
) -> Result<Option<Vec<u8>>, String> {
   unsafe extern "C" fn take(slot: *mut c_void, bytes: *const u8, len: usize) {
      if !slot.is_null() && !bytes.is_null() {
         let reply = unsafe { std::slice::from_raw_parts(bytes, len) };
         unsafe { *slot.cast::<Option<Vec<u8>>>() = Some(reply.to_vec()) };
      }
   }

   let own = |library: &mut Library| (library.owner == owner).then_some(library.module);
   let module = usize::try_from(library)
      .ok()
      .and_then(|id| with_live(id, own)?);
   let module = module.ok_or("no such library")?;
   let function = CString::new(name)
      .ok()
      .and_then(|name| unsafe { module.symbol::<Call>(&name) });
   let function = function.ok_or_else(|| format!("the library exports no {name}"))?;
   let mut reply: Option<Vec<u8>> = None;
   unsafe { function(arg.as_ptr(), arg.len(), take, (&raw mut reply).cast()) };
   Ok(reply)
}

#[cfg(inline_hooks)]
fn detach(target: usize, hook: Hook) {
   if let Err(error) = unsafe { hook.detach() } {
      log::error!("native: unhooking {target:#x}: {error}");
   }
}

#[cfg(not(inline_hooks))]
const fn detach(_: usize, (): Hook) {}

#[cfg(inline_hooks)]
pub(super) unsafe fn hook(
   id: usize,
   target: *mut c_void,
   detour: *mut c_void,
   original: *mut *mut c_void,
) -> bool {
   use std::{
      ptr::NonNull,
      sync::atomic::AtomicPtr,
   };

   let Some((target, detour)) = NonNull::new(target).zip(NonNull::new(detour)) else {
      return false;
   };
   if original.is_null() || !original.is_aligned() || !is_live(id) {
      return false;
   }
   let original = unsafe { AtomicPtr::from_ptr(original) };
   let hook = match unsafe { Hook::attach_into(target, detour, original) } {
      Ok(hook) => hook,
      Err(error) => {
         log::error!("[{}] native hook: {error}", owner(id));
         return false;
      },
   };
   let target = target.addr().get();
   let mut hook = Some(hook);
   with_live(id, |library| {
      library.hooks.extend(hook.take().map(|hook| (target, hook)))
   });
   let Some(stray) = hook else {
      return true;
   };
   detach(target, stray);
   false
}

#[cfg(not(inline_hooks))]
pub(super) const unsafe fn hook(
   _: usize,
   _: *mut c_void,
   _: *mut c_void,
   _: *mut *mut c_void,
) -> bool {
   false
}

pub(super) fn unhook(id: usize, target: usize) -> bool {
   let hook = with_live(id, |library| {
      let at = library
         .hooks
         .iter()
         .position(|(hooked, _)| *hooked == target)?;
      Some(library.hooks.swap_remove(at))
   });
   let Some((target, hook)) = hook.flatten() else {
      return false;
   };
   detach(target, hook);
   true
}

#[cfg(test)]
impl Library {
   pub(super) fn stand_in(behind: Behind) -> Self {
      Self {
         owner: String::new(),
         sha256: String::new(),
         module: Module::NONE,
         live: true,
         awaits_plugin: false,
         hooks: Vec::new(),
         behind,
      }
   }
}
