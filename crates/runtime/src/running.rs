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
   registry::GatewayRegistry,
};

use crate::{
   Error,
   Platform,
   atomic_file,
   choices,
   gateway,
   manage,
   remote,
   seal,
   wasm,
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

   pub fn choices_path(&self) -> PathBuf {
      self.at("plugins.json")
   }

   pub fn plugins_dir(&self) -> PathBuf {
      self.at("plugins")
   }

   pub fn recordings_path(&self) -> PathBuf {
      self.at("recordings-folder.txt")
   }

   pub fn storage_path(&self, plugin: &str) -> PathBuf {
      let mut path = self.at("storage");
      path.push(format!("{plugin}.json"));
      path
   }

   pub fn files_dir(&self) -> PathBuf {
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

pub fn set_safe_mode(on: bool) {
   SAFE_MODE.store(on, Ordering::Release);
}

#[must_use]
pub fn staff_enabled() -> bool {
   STAFF.load(Ordering::Acquire)
}

pub fn set_staff_enabled(on: bool) {
   STAFF.store(on, Ordering::Release);
   choices::save();
}

#[must_use]
pub fn remote_shell_enabled() -> bool {
   remote::enabled()
}

pub fn set_remote_shell_flag(on: bool) {
   remote::set_flag(on);
}

pub fn set_remote_shell_enabled(on: bool) {
   remote::set_enabled(on);
   choices::save();
}

#[must_use]
pub fn first_time(name: &str, value: &str) -> bool {
   let Some(state) = state() else {
      return false;
   };
   let note = state.at(&format!("{name}.shown"));
   let shown = fs::read(&note).is_ok_and(|shown| shown == value.as_bytes());
   !shown && atomic_file::replace(&note, value.as_bytes()).is_ok()
}

pub fn refresh_settings() {
   if let Some(platform) = platform() {
      platform.refresh();
   }
}

pub fn toast(message: &str) {
   if let Some(platform) = platform() {
      platform.toast(message);
   }
}

pub struct Plugin {
   pub code: Vec<u8>,
   pub name: String,
}

pub const WASM_MAGIC: &[u8] = b"\0asm";

#[must_use]
pub fn is_wasm(bytes: &[u8]) -> bool {
   seal::is_sealed(bytes) || bytes.starts_with(WASM_MAGIC)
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
   Ok(images.swap_remove(found.ok_or(Error::NoTarget)?))
}

pub fn hook_walked(
   image: &Image<'static>,
   walked: GatewayRegistry,
) -> Result<&'static GatewayRegistry, Error> {
   log::info!("gateway registry: {} events", walked.iter().count());
   gateway::swap(image, walked)
}

pub fn hook(image: &Image<'static>) -> Result<&'static GatewayRegistry, Error> {
   let walked = GatewayRegistry::locate(image)?;
   hook_walked(image, walked)
}

pub fn start(
   platform: &'static dyn Platform,
   home: PathBuf,
   bundled: Vec<Plugin>,
) -> Result<Started, Error> {
   let image = target()?;
   hook(&image)?;
   start_hooked(platform, image, home, bundled)
}

pub fn start_hooked(
   platform: &'static dyn Platform,
   image: Image<'static>,
   home: PathBuf,
   bundled: Vec<Plugin>,
) -> Result<Started, Error> {
   set_platform(platform);
   let started = State { home, image };
   RUNNING.set(started).map_err(|_| Error::AlreadyStarted)?;
   let state = state().ok_or(Error::NotStarted)?;

   let first_run = !state.choices_path().exists();
   platform.before_plugins(&state.home);
   let plugins = load(state, bundled)?;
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
   let (folder, path) = (state.plugins_dir(), state.choices_path());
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
      Ok(host) => host.load_installed(&folder, &path, components),
      Err(error) => {
         log::error!("plugins are off: {error}");
         Vec::new()
      },
   };
   manage::hide_secrets();
   Ok(running)
}
