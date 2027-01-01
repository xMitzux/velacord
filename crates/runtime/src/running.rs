use std::{
   collections::BTreeMap,
   fs,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_hook::image::{
   BuildId,
   Image,
};
use phoenix_sigs::{
   LIBRARIES,
   registry::EventTable,
};

use crate::{
   Error,
   Platform,
   choices,
   gateway,
   manage,
   remote,
   seal,
   wasm,
   whole_file,
};

pub struct State {
   pub home:  PathBuf,
   pub image: Image<'static>,
}

static RUNNING: OnceLock<State> = OnceLock::new();
static PLATFORM: OnceLock<&'static dyn Platform> = OnceLock::new();
static DISCORD_FILES: OnceLock<PathBuf> = OnceLock::new();

static SAFE_MODE: AtomicBool = AtomicBool::new(false);
static STAFF: AtomicBool = AtomicBool::new(false);

impl State {
   fn at(&self, name: &str) -> PathBuf {
      self.home.join(name)
   }

   pub fn file_of_choices(&self) -> PathBuf {
      self.at("plugins.json")
   }

   pub fn folder_for_plugins(&self) -> PathBuf {
      self.at("plugins")
   }

   pub fn recordings_path(&self) -> PathBuf {
      self.at("recordings-folder.txt")
   }

   pub fn file_in_storage(&self, plugin: &str) -> PathBuf {
      let mut path = self.at("storage");
      path.push(format!("{plugin}.json"));
      path
   }

   pub fn folder_for_files(&self) -> PathBuf {
      let known = DISCORD_FILES.get().map(PathBuf::as_path);
      let around = || self.home.parent().unwrap_or(&self.home);
      known.unwrap_or_else(around).to_owned()
   }
}

#[must_use]
pub fn state() -> Option<&'static State> {
   RUNNING.get()
}

#[must_use]
pub fn platform() -> Option<&'static dyn Platform> {
   PLATFORM.get().copied()
}

pub fn set_platform(platform: &'static dyn Platform) {
   PLATFORM.get_or_init(|| platform);
}

pub fn set_files_dir(dir: PathBuf) {
   DISCORD_FILES.get_or_init(|| dir);
}

#[must_use]
pub fn safe_mode() -> bool {
   SAFE_MODE.load(Ordering::Acquire)
}

pub fn turn_safe_mode(on: bool) {
   SAFE_MODE.store(on, Ordering::Release);
}

#[must_use]
pub fn is_staff_allowed() -> bool {
   STAFF.load(Ordering::Acquire)
}

pub fn allow_staff(on: bool) {
   STAFF.store(on, Ordering::Release);
   choices::save();
}

#[must_use]
pub fn is_shell_allowed() -> bool {
   remote::enabled()
}

pub fn mark_shell(on: bool) {
   remote::set_flag(on);
}

pub fn allow_shell(on: bool) {
   remote::set_enabled(on);
   choices::save();
}

#[must_use]
pub fn only_once(name: &str) -> bool {
   let note = state().map(|state| state.at(&format!("{name}.shown")));
   note.is_some_and(|note| !note.exists() && whole_file::replace(&note, b"").is_ok())
}

pub fn never_ran(name: &str, value: &str) -> bool {
   let Some(state) = state() else {
      return false;
   };
   let note = state.at(&format!("{name}.shown"));
   let shown = fs::read(&note).is_ok_and(|shown| shown == value.as_bytes());
   !shown && whole_file::replace(&note, value.as_bytes()).is_ok()
}

pub fn redraw_settings() {
   let Some(entries_for) = platform() else {
      return;
   };
   entries_for.refresh();
}

pub fn toast(message: &str) {
   let Some(entries_for) = platform() else {
      return;
   };
   entries_for.toast(message);
}

pub struct Plugin {
   pub code: Vec<u8>,
   pub name: String,
}

pub const WASM_START: &[u8] = b"\0asm";

#[must_use]
pub fn is_wasm(bytes: &[u8]) -> bool {
   seal::is_sealed(bytes) || bytes.starts_with(WASM_START)
}

pub struct Started {
   pub build:   Option<BuildId>,
   pub target:  String,
   pub plugins: Vec<String>,
}

pub fn target() -> Result<Image<'static>, Error> {
   let mut images = unsafe { Image::loaded() };
   let place = |library: &&str| {
      images
         .iter()
         .position(|image| image.file_name() == *library)
   };
   let mut found = LIBRARIES.iter().find_map(place);
   if cfg!(windows) && !images.is_empty() {
      found = found.or(Some(0));
   }
   let found = found.ok_or_else(|| format!("none of {LIBRARIES:?} is loaded"))?;
   Ok(images.swap_remove(found))
}

pub fn hook_found(
   image: &Image<'static>,
   walked: EventTable,
) -> Result<&'static EventTable, Error> {
   log::info!("events: Discord lists {}", walked.iter().count());
   gateway::swap(image, walked)
}

pub fn hook(image: &Image<'static>) -> Result<&'static EventTable, Error> {
   let walked = EventTable::locate(image)?;
   hook_found(image, walked)
}

pub fn start_with_hooks(
   image: Image<'static>,
   home: PathBuf,
   platform: &'static dyn Platform,
   bundled: Vec<Plugin>,
) -> Result<Started, Error> {
   set_platform(platform);
   let started = State { home, image };
   RUNNING.set(started).map_err(|_| Error::AlreadyStarted)?;
   let state = state().ok_or(Error::NotStarted)?;

   let first_run = !state.file_of_choices().exists();
   platform.ahead_of_plugins(&state.home);
   let plugins = load(state, bundled)?;
   wasm::lock_screen::after_plugins();
   platform.started(first_run, &plugins);
   Ok(Started {
      build: state.image.build_id,
      target: state.image.path.clone(),
      plugins,
   })
}

fn note_scripts(folder: &Path) {
   let files = fs::read_dir(folder).into_iter().flatten().flatten();
   let names = files.map(|file| file.path()).filter(|file| {
      let ending = file.extension();
      ending.is_some_and(|ending| ending.eq_ignore_ascii_case("js"))
   });
   let left = names
      .filter_map(|file| Some(file.file_stem()?.to_string_lossy().into_owned()))
      .collect::<Vec<_>>();
   if !left.is_empty() {
      log::warn!("JavaScript plugins no longer run: {}", left.join(", "));
   }
}

fn load(state: &'static State, bundled: Vec<Plugin>) -> Result<Vec<String>, Error> {
   let (folder, path) = (state.folder_for_plugins(), state.file_of_choices());
   let saved = choices::load(&path)?;
   STAFF.store(saved.staff, Ordering::Release);
   remote::set_flag(saved.remote_shell);
   if let Some(platform) = platform() {
      platform.staff(&state.image);
   }
   note_scripts(&folder);
   let components = bundled
      .into_iter()
      .map(|Plugin { code, name }| (name, seal::open(code)))
      .collect::<BTreeMap<_, _>>();
   let running = match wasm::start(&state.home) {
      Ok(host) => host.load_present(&folder, &path, components),
      Err(error) => {
         log::error!("no plugins this time: {error}");
         Vec::new()
      },
   };
   manage::hide_secrets();
   Ok(running)
}
