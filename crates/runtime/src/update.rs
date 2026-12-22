use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   fs,
   io::{
      self,
      ErrorKind,
   },
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
   },
   thread,
   time::Duration,
};

use crate::{
   ChoiceSpec,
   Notice,
   atomic_file,
   permissions::{
      Permission,
      Permissions,
   },
};
pub const VERSION: &str = env!("PHOENIX_VERSION");
pub const SITE: &str = "https://velacord.dev/";
pub const ASSETS: &str = "https://assets.velacord.dev/";
pub const RELEASES: &str = "https://github.com/xMitzux/velacord-releases/releases/latest/download/";
pub const DISCORD_BUILDS: &str = "https://update.velacord.dev/discord.json";

const SIGNING_KEYS: [[u8; 32]; 2] = [
   [
      0x13, 0x2A, 0x8F, 0x81, 0x65, 0xB5, 0x35, 0x6A, 0x1D, 0x75, 0x01, 0xB9, 0x8C, 0x84, 0xAD,
      0x22, 0xD1, 0x76, 0x1A, 0xAB, 0x9A, 0x00, 0x4E, 0xC7, 0x3D, 0xDE, 0xC3, 0xF9, 0x71, 0xDC,
      0x9D, 0xFB,
   ],
   [
      0x5C, 0xC3, 0xC6, 0x68, 0xC7, 0xDB, 0x34, 0xA6, 0xFE, 0x02, 0x36, 0x23, 0xD2, 0xC7, 0xBB,
      0xF8, 0x21, 0xB5, 0x5E, 0x05, 0x3B, 0x57, 0x9D, 0x00, 0x43, 0x72, 0x5E, 0xFF, 0x75, 0xBA,
      0xA3, 0x2E,
   ],
];

static HASHES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

#[used]
static MARKER: &str = concat!("phoenix-version:", env!("PHOENIX_VERSION"), ";");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Channel {
   #[default]
   Stable,
   Prerelease,
}

impl Channel {
   pub const ALL: [Self; 2] = [Self::Stable, Self::Prerelease];

   #[must_use]
   pub const fn name(self) -> &'static str {
      match self {
         Self::Stable => "stable",
         Self::Prerelease => "prerelease",
      }
   }

   #[must_use]
   pub const fn label(self) -> &'static str {
      match self {
         Self::Stable => "Stable",
         Self::Prerelease => "Prerelease",
      }
   }

   #[must_use]
   pub fn parse(name: &str) -> Option<Self> {
      Self::ALL
         .into_iter()
         .find(|channel| channel.name() == name.trim())
   }

   #[must_use]
   pub fn assets(self) -> String {
      match self {
         Self::Stable => ASSETS.to_owned(),
         Self::Prerelease => format!("{ASSETS}prerelease/"),
      }
   }

   #[must_use]
   pub fn discord_builds(self) -> String {
      format!("{}discord.json", self.assets())
   }

   #[must_use]
   pub fn android_builds(self) -> String {
      match self {
         Self::Stable => DISCORD_BUILDS.to_owned(),
         Self::Prerelease => self.discord_builds(),
      }
   }

   #[must_use]
   pub fn of_build() -> Self {
      Self::of_version(VERSION)
   }

   #[must_use]
   pub fn of_version(version: &str) -> Self {
      if version.contains("-pre.") {
         Self::Prerelease
      } else {
         Self::Stable
      }
   }

   #[must_use]
   pub fn from_conf(text: &str) -> Self {
      text
         .lines()
         .rev()
         .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "channel").then_some(value)
         })
         .and_then(Self::parse)
         .unwrap_or_default()
   }
}

static CHANNEL: Mutex<Option<Channel>> = Mutex::new(None);

const CONF: &str = "launcher.conf";

#[must_use]
pub fn channel() -> Channel {
   let mut current = CHANNEL.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(channel) = *current {
      return channel;
   }
   let Some(state) = crate::state() else {
      return Channel::default();
   };
   let channel = match fs::read_to_string(state.home.join(CONF)) {
      Ok(text) => Channel::from_conf(&text),
      Err(err) => {
         if err.kind() != ErrorKind::NotFound {
            log::warn!("{CONF}: {err}, using the stable channel");
         }
         Channel::default()
      },
   };
   *current = Some(channel);
   channel
}

#[must_use]
pub fn assets() -> String {
   channel().assets()
}

pub fn discord_builds() -> Result<Vec<u8>, crate::fetch::FetchError> {
   discord_builds_of(channel())
}

pub fn discord_builds_of(channel: Channel) -> Result<Vec<u8>, crate::fetch::FetchError> {
   discord_builds_with(channel, crate::fetch::get)
}

fn discord_builds_with(
   channel: Channel,
   get: impl Fn(&str) -> Result<Vec<u8>, crate::fetch::FetchError>,
) -> Result<Vec<u8>, crate::fetch::FetchError> {
   match get(&channel.discord_builds()) {
      Err(crate::fetch::FetchError::Status { status: 404, .. }) if channel == Channel::Stable => {
         get(DISCORD_BUILDS)
      },
      other => other,
   }
}

pub fn select_channel(channel: Channel) -> Result<(), String> {
   let state = crate::state().ok_or("the runtime has not started")?;
   let path = state.home.join(CONF);
   let text = match fs::read_to_string(&path) {
      Ok(text) => text,
      Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
      Err(err) => return Err(format!("{}: {err}", path.display())),
   };
   atomic_file::replace(&path, with_channel(&text, channel).as_bytes())
      .map_err(|err| format!("{}: {err}", path.display()))?;
   *CHANNEL.lock().unwrap_or_else(PoisonError::into_inner) = Some(channel);
   *FOUND.lock().unwrap_or_else(PoisonError::into_inner) = None;
   *CATALOG.lock().unwrap_or_else(PoisonError::into_inner) = Catalog::Unfetched;
   log::info!("update channel: {}", channel.name());
   crate::refresh_settings();
   Ok(())
}

fn with_channel(conf: &str, channel: Channel) -> String {
   let mut text = conf
      .lines()
      .filter(|line| {
         line
            .split_once('=')
            .is_none_or(|(key, _)| key.trim() != "channel")
      })
      .fold(String::new(), |mut text, line| {
         text.push_str(line);
         text.push('\n');
         text
      });
   text.push_str("channel=");
   text.push_str(channel.name());
   text.push('\n');
   text
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LoaderUpdates {
   InApp,
   #[default]
   ByHand,
   Development(Option<PathBuf>),
}

impl LoaderUpdates {
   #[must_use]
   pub const fn in_app(&self) -> bool {
      matches!(self, Self::InApp)
   }

   #[must_use]
   pub const fn development(&self) -> bool {
      matches!(self, Self::Development(_))
   }

   #[must_use]
   pub fn development_note(&self) -> Option<String> {
      let Self::Development(path) = self else {
         return None;
      };
      Some(path.as_ref().map_or_else(
         || "Development build: loader updates are off".to_owned(),
         |path| {
            format!(
               "Development build ({}): loader updates are off",
               path.display()
            )
         },
      ))
   }
}

fn loader_updates() -> LoaderUpdates {
   crate::platform().map_or_else(LoaderUpdates::default, crate::Platform::loader_updates)
}

fn wanted(loader: &str, running: &str, channel: Channel) -> bool {
   loader > running || (Channel::of_version(running) != channel && loader != running)
}

fn offered(loader: &str, running: &str, channel: Channel, updates: &LoaderUpdates) -> bool {
   !updates.development() && wanted(loader, running, channel)
}

#[derive(serde::Deserialize)]
pub(crate) struct Site {
   loader:        String,
   #[serde(default)]
   loader_crcs:   BTreeMap<String, u32>,
   #[serde(default)]
   launcher_crcs: BTreeMap<String, u32>,
   plugins:       BTreeMap<String, u32>,
   #[serde(default)]
   wasm_plugins:  BTreeMap<String, u32>,
   #[serde(default)]
   discord_loaders: BTreeMap<String, DiscordLoader>,
   #[serde(default)]
   sha256:          BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct DiscordLoader {
   pub release: String,
   pub version: String,
}

impl Site {
   pub(crate) fn lists(&self, name: &str) -> bool {
      self.wasm_plugins.contains_key(name) || self.plugins.contains_key(name)
   }

   pub(crate) fn fetch() -> Result<Self, String> {
      let base = assets();
      let body =
         crate::fetch::get(&format!("{base}version.json")).map_err(|err| err.to_string())?;
      let signature = crate::fetch::get(&format!("{base}version.sig"))
         .map_err(|err| format!("version.sig: {err}"))?;
      signed_by(&SIGNING_KEYS, &body, &signature)?;
      let site: Self =
         serde_json::from_slice(&body).map_err(|err| format!("version.json: {err}"))?;
      HASHES
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .clone_from(&site.sha256);
      Ok(site)
   }

   pub(crate) fn selected(&self, name: &str) -> Result<crate::Code, String> {
      if outdated(&self.loader) {
         return Err(format!("update Velacord to {} first", self.loader));
      }
      if let Some(&crc) = self.wasm_plugins.get(name) {
         download_component(name, Some(crc)).map(crate::Code::Wasm)
      } else if let Some(&crc) = self.plugins.get(name) {
         download_plugin(name, Some(crc)).map(crate::Code::Js)
      } else {
         Err(format!("{name} is no longer in the official catalog"))
      }
   }
}

#[derive(Clone)]
pub struct Update {
   pub loader:      Option<String>,
   pub loader_crcs: BTreeMap<String, u32>,
   pub plugins:     Vec<String>,
   pub plugin_crcs: BTreeMap<String, u32>,
   pub wasm:        BTreeSet<String>,
   pub origins:     BTreeMap<String, crate::repos::Download>,
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub struct Listed {
   pub name:        String,
   pub description: String,
   #[serde(default)]
   pub warning:     Option<String>,
   #[serde(default, skip_serializing_if = "crate::PluginPlatform::unrestricted")]
   pub platform:    crate::PluginPlatform,
   #[serde(default)]
   pub format:      Format,
   #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
   pub repo:        Option<String>,
   #[serde(skip)]
   pub download:    Option<crate::repos::Download>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
   #[default]
   Js,
   Wasm,
}

impl Format {
   #[must_use]
   pub const fn extension(self) -> &'static str {
      match self {
         Self::Js => "js",
         Self::Wasm => "wasm",
      }
   }
}

#[derive(Clone)]
pub enum Catalog {
   Unfetched,
   Loading,
   Loaded(Vec<Listed>),
   Failed(String),
}

const CATALOG_WAITS: [Duration; 3] = [
   Duration::from_secs(2),
   Duration::from_secs(5),
   Duration::from_secs(15),
];

static CATALOG: Mutex<Catalog> = Mutex::new(Catalog::Unfetched);
static FOUND: Mutex<Option<Update>> = Mutex::new(None);
static ANNOUNCED: Mutex<Option<(Option<String>, Vec<String>)>> = Mutex::new(None);
static LAUNCHERS: Mutex<BTreeMap<String, u32>> = Mutex::new(BTreeMap::new());
static KEPT: Mutex<Option<DiscordLoader>> = Mutex::new(None);
static PROGRESS: Mutex<Progress> = Mutex::new(Progress::Idle);

enum Outcome {
   Installed,
   Declined(Vec<Permission>),
}

fn plugin_note(name: &str) -> Option<String> {
   let listed = match catalog() {
      Catalog::Loaded(listed) => listed,
      _ => load_catalog().ok()?,
   };
   listed
      .into_iter()
      .find(|entry| entry.name == name)?
      .warning
      .filter(|note| !note.is_empty())
}

fn allowed(name: &str, adds: &[Permission]) -> bool {
   let Some(platform) = crate::platform() else {
      return false;
   };
   let plugin = crate::display::display_name(name);
   let reach = adds
      .iter()
      .map(|permission| format!("- {}: {}", permission.label(), permission.summary()))
      .collect::<Vec<_>>()
      .join("\n");
   let why = plugin_note(name).map_or_else(String::new, |note| format!("\n\nWhat it does: {note}"));
   let message = format!(
      "The update for {plugin} also asks for:\n{reach}{why}\n\nAllow it only if you trust \
       {plugin}. If you pick Not Now, it keeps running the copy you have."
   );
   let picked = platform.choose(
      Some(&format!("Allow {plugin}'s update?")),
      Some(&message),
      &[
         ChoiceSpec::new("Allow and Update", true),
         ChoiceSpec::new("Not Now", false),
      ],
   );
   log::info!("{plugin}'s update asks for {adds:?}: {picked:?}");
   matches!(picked, Ok(Some(0)))
}

enum Progress {
   Idle,
   Running(String),
   Finished(String),
}

#[must_use]
pub struct Slot {
   result: Option<String>,
}

impl Slot {
   pub fn step(&self, step: impl Into<String>) {
      *progress() = Progress::Running(step.into());
      crate::refresh_settings();
   }

   pub fn finish(mut self, result: Option<String>) {
      self.result = result;
   }
}

impl Drop for Slot {
   fn drop(&mut self) {
      *progress() = self
         .result
         .take()
         .map_or(Progress::Idle, Progress::Finished);
      crate::refresh_settings();
   }
}

fn progress() -> MutexGuard<'static, Progress> {
   PROGRESS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn begin(step: impl Into<String>) -> Option<Slot> {
   let mut progress = progress();
   if matches!(*progress, Progress::Running(_)) {
      return None;
   }
   *progress = Progress::Running(step.into());
   drop(progress);
   crate::refresh_settings();
   Some(Slot { result: None })
}

pub fn found() -> Option<Update> {
   FOUND.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

#[must_use]
pub fn status() -> Option<String> {
   match &*progress() {
      Progress::Idle => None,
      Progress::Running(line) | Progress::Finished(line) => Some(line.clone()),
   }
}

#[must_use]
pub fn busy() -> bool {
   matches!(*progress(), Progress::Running(_))
}

pub fn catalog() -> Catalog {
   CATALOG
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone()
}

pub fn refresh_catalog() {
   {
      let mut catalog = CATALOG.lock().unwrap_or_else(PoisonError::into_inner);
      if matches!(*catalog, Catalog::Loaded(_)) {
         *catalog = Catalog::Unfetched;
      }
   }
   fetch_catalog();
}

fn load_catalog() -> Result<Vec<Listed>, String> {
   crate::fetch::get(&format!("{}plugins/index.json", assets()))
      .map_err(|err| err.to_string())
      .and_then(|body| serde_json::from_slice(&body).map_err(|err| err.to_string()))
}

fn with_retries<T>(
   waits: &[Duration],
   mut load: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
   let mut result = load();
   for wait in waits {
      let Err(err) = &result else { break };
      log::info!("plugin list: {err}, trying again");
      thread::sleep(*wait);
      result = load();
   }
   result
}

pub fn fetch_catalog() {
   {
      let mut catalog = CATALOG.lock().unwrap_or_else(PoisonError::into_inner);
      if matches!(*catalog, Catalog::Loading | Catalog::Loaded(_)) {
         return;
      }
      *catalog = Catalog::Loading;
   }
   thread::spawn(|| {
      let fetched = with_retries(&CATALOG_WAITS, load_catalog);
      *CATALOG.lock().unwrap_or_else(PoisonError::into_inner) = match fetched {
         Ok(listed) => Catalog::Loaded(listed),
         Err(err) => {
            log::info!("plugin list: {err}");
            Catalog::Failed(err)
         },
      };
      crate::refresh_settings();
   });
}

pub fn install_listed(name: &str) -> Result<crate::installer::Installed, crate::Error> {
   if let Some(version) = found().and_then(|update| update.loader) {
      return Err(crate::Error::LoaderOutdated { version });
   }
   let site = Site::fetch().map_err(crate::Error::Unverified)?;
   let (asset, bytes) = if let Some(&crc) = site.wasm_plugins.get(name) {
      (format!("{name}.wasm"), download_component(name, Some(crc)))
   } else if let Some(&crc) = site.plugins.get(name) {
      let asset = format!("{name}.js");
      (
         asset.clone(),
         fetch_asset(&asset).and_then(|bytes| check_crc(&asset, crc, &bytes).map(|()| bytes)),
      )
   } else {
      return Err(crate::Error::Unverified(format!(
         "{name} is not in the official catalog"
      )));
   };
   let bytes = bytes.map_err(crate::Error::Unverified)?;
   crate::add_verified(
      name.to_owned(),
      bytes,
      &format!("{}plugins/{asset}", assets()),
      None,
   )
}

pub fn install_item(item: &Listed) -> Result<crate::installer::Installed, crate::Error> {
   match (&item.repo, &item.download) {
      (Some(repo), Some(download)) => crate::repos::install(repo, &item.name, download),
      _ => install_listed(&item.name),
   }
}

#[must_use]
pub fn outdated(min_velacord: &str) -> bool {
   VERSION != "0" && min_velacord > VERSION
}

fn query() -> Result<Option<Update>, String> {
   let site = Site::fetch()?;
   let kept = crate::platform()
      .and_then(<dyn crate::Platform>::discord_build)
      .and_then(|build| site.discord_loaders.get(&build).cloned());
   let updates = loader_updates();
   let channel = channel();
   let screen = updates.development() && wanted(&site.loader, VERSION, channel);
   let loader =
      (kept.is_none() && offered(&site.loader, VERSION, channel, &updates)).then_some(site.loader);
   let plugins_wait = kept.is_some() || (loader.is_some() && !updates.in_app());
   KEPT
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone_from(&kept);
   let mut plugins = Vec::new();
   let mut plugin_crcs = BTreeMap::new();
   let mut wasm = BTreeSet::new();
   let running = if plugins_wait {
      Vec::new()
   } else {
      crate::plugins()
   };
   let sources = crate::repos::sources();
   let mut from_repos = Vec::new();
   for plugin in running {
      if let Some(repo) = sources.get(&plugin.name) {
         from_repos.push((plugin.name, repo.clone()));
         continue;
      }
      let component = site.wasm_plugins.get(&plugin.name);
      if component.is_none() && crate::runs_wasm(&plugin.name) {
         continue;
      }
      let Some(&crc) = component.or_else(|| site.plugins.get(&plugin.name)) else {
         continue;
      };
      if crate::installed_crc(&plugin.name).is_none_or(|running| running == crc) {
         continue;
      }
      if screen && needs_newer_loader(&plugin.name, component.is_some(), crc) {
         continue;
      }
      if component.is_some() {
         wasm.insert(plugin.name.clone());
      }
      plugin_crcs.insert(plugin.name.clone(), crc);
      plugins.push(plugin.name);
   }
   let mut origins = BTreeMap::new();
   for newer in crate::repos::updates(&from_repos) {
      if newer.wasm {
         wasm.insert(newer.name.clone());
      }
      plugin_crcs.insert(newer.name.clone(), newer.crc);
      origins.insert(newer.name.clone(), newer.download);
      plugins.push(newer.name);
   }
   *LAUNCHERS.lock().unwrap_or_else(PoisonError::into_inner) = site.launcher_crcs;
   let update = (loader.is_some() || !plugins.is_empty()).then_some(Update {
      loader,
      loader_crcs: site.loader_crcs,
      plugins,
      plugin_crcs,
      wasm,
      origins,
   });
   FOUND
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone_from(&update);
   crate::refresh_settings();
   Ok(update)
}

fn needs_newer_loader(name: &str, wasm: bool, crc: u32) -> bool {
   let declared = if wasm {
      download_component(name, Some(crc))
         .map(|bytes| crate::wasm::min_velacord(&crate::seal::open(bytes)))
   } else {
      download_plugin(name, Some(crc))
         .map(|source| crate::Header::from(source.as_str()).min_velacord)
   };
   match declared {
      Ok(min) => {
         let newer = min.as_deref().is_some_and(outdated);
         if newer {
            log::info!(
               "{name}'s update needs Velacord {min:?}, held back on this development build"
            );
         }
         newer
      },
      Err(err) => {
         log::info!("{name}'s update: {err}, held back on this development build");
         true
      },
   }
}

pub fn check_blocking() -> Result<Option<Update>, String> {
   query()
}

#[must_use]
pub fn kept_loader() -> Option<DiscordLoader> {
   KEPT.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

#[must_use]
pub fn launcher_crcs() -> BTreeMap<String, u32> {
   LAUNCHERS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone()
}

pub fn download_verified(asset: &str, magic: &[u8], expected_crc: u32) -> Result<Vec<u8>, String> {
   let bytes = fetch_asset(asset)?;
   verify_asset(asset, magic, expected_crc, &bytes)?;
   Ok(bytes)
}

pub fn download_released(asset: &str, magic: &[u8], expected_crc: u32) -> Result<Vec<u8>, String> {
   let bytes = crate::fetch::get(&format!("{RELEASES}{asset}"))
      .map_err(|err| format!("download {asset}: {err}"))?;
   verify_asset(asset, magic, expected_crc, &bytes)?;
   Ok(bytes)
}

fn fetch_asset(asset: &str) -> Result<Vec<u8>, String> {
   crate::fetch::get(&format!("{}plugins/{asset}", assets()))
      .map_err(|err| format!("download {asset}: {err}"))
}

fn verify_asset(asset: &str, magic: &[u8], expected: u32, bytes: &[u8]) -> Result<(), String> {
   if !bytes.starts_with(magic) && !(magic == crate::WASM_MAGIC && crate::seal::is_sealed(&bytes)) {
      return Err(format!("the downloaded {asset} is not what the site lists"));
   }
   check_crc(asset, expected, bytes)
}

fn check_crc(asset: &str, expected: u32, bytes: &[u8]) -> Result<(), String> {
   let actual = crc32fast::hash(bytes);
   if actual != expected {
      return Err(format!(
         "CRC mismatch for {asset} (got {actual:#x}, expected {expected:#x})"
      ));
   }
   check_sha(asset, bytes)
}

fn listed_sha(asset: &str) -> Option<String> {
   HASHES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .get(asset)
      .cloned()
}

fn check_sha(asset: &str, bytes: &[u8]) -> Result<(), String> {
   let actual = crate::repos::sha256(bytes);
   if listed_sha(asset).is_some_and(|listed| listed.eq_ignore_ascii_case(&actual)) {
      return Ok(());
   }
   Site::fetch()?;
   match listed_sha(asset) {
      Some(listed) if listed.eq_ignore_ascii_case(&actual) => Ok(()),
      Some(_) => Err(format!("SHA-256 mismatch for {asset}")),
      None => Err(format!("{asset} is not listed in the signed version.json")),
   }
}

fn signed_by(keys: &[[u8; 32]], body: &[u8], signature: &[u8]) -> Result<(), String> {
   use base64::Engine as _;
   let text = std::str::from_utf8(signature)
      .map_err(|_| "version.sig is not text".to_owned())?
      .trim();
   let raw = base64::engine::general_purpose::STANDARD
      .decode(text)
      .map_err(|_| "version.sig is not base64".to_owned())?;
   let raw: [u8; 64] = raw
      .try_into()
      .map_err(|_| "version.sig has the wrong length".to_owned())?;
   let signature = ed25519_dalek::Signature::from_bytes(&raw);
   let trusted = keys.iter().any(|key| {
      ed25519_dalek::VerifyingKey::from_bytes(key)
         .is_ok_and(|key| key.verify_strict(body, &signature).is_ok())
   });
   if trusted {
      Ok(())
   } else {
      Err("version.json is not signed by Velacord".to_owned())
   }
}

pub fn download_loader(
   asset: &str,
   magic: &[u8],
   version: &str,
   update: &Update,
) -> Result<Vec<u8>, String> {
   let bytes = fetch_asset(asset)?;
   if !bytes.starts_with(magic) && !(magic == crate::WASM_MAGIC && crate::seal::is_sealed(&bytes)) {
      return Err(format!("the downloaded {asset} is not a loader binary"));
   }
   verify_loader(asset, version, &bytes, update)?;
   Ok(bytes)
}

pub fn check() {
   thread::spawn(check_and_notify);
}

fn query_logged() -> Result<Option<Update>, String> {
   let answer = query();
   match &answer {
      Ok(Some(_)) => {},
      Ok(None) => log::info!("up to date ({VERSION})"),
      Err(err) => log::info!("update check: {err}"),
   }
   answer
}

pub fn test_build() -> bool {
   std::env::var_os("VELACORD_DEVTOOLS").is_some()
}

fn announce(update: &Update) {
   if test_build() {
      log::info!("update available, not shown on this test build: {:?}", update.loader);
      return;
   }
   log::info!(
      "update available: loader {:?}, plugins {:?}",
      update.loader,
      update.plugins
   );
   if let Some(platform) = crate::platform() {
      platform.notify(Notice::UpdateAvailable(update));
   }
}

pub fn check_and_notify() {
   if test_build() {
      return;
   }
   let Ok(Some(update)) = query_logged() else {
      return;
   };
   let restored = restore_permissions(&update);
   if !restored.is_empty() {
      log::info!("restored permissions of {restored:?}");
      forget_updated(&restored);
      if let Some(platform) = crate::platform() {
         platform.notify(Notice::PluginsUpdated(&restored));
      }
   }
   if let Some(update) = found() {
      announce(&update);
   }
}

pub fn check_now() {
   fetch_catalog();
   if test_build() {
      crate::toast("This is a test build, so updates are off");
      return;
   }
   let Some(slot) = begin("Checking for updates...") else {
      log::info!("update check: already running");
      crate::toast("Update check already in progress...");
      return;
   };
   thread::spawn(move || {
      match query_logged() {
         Ok(Some(update)) => {
            drop(slot);
            announce(&update);
         },
         Ok(None) => {
            let (line, toast) = loader_updates().development_note().map_or_else(
               || {
                  (
                     format!("Velacord {VERSION} is up to date."),
                     "Velacord is up to date",
                  )
               },
               |note| {
                  (
                     format!("{note}. Plugins are up to date."),
                     "Plugins are up to date",
                  )
               },
            );
            slot.finish(Some(line));
            crate::toast(toast);
         },
         Err(err) => {
            log::info!("update check: {err}");
            let msg = "Couldn't reach the update server right now. Velacord tries again later.";
            slot.finish(Some(msg.to_owned()));
            crate::toast(msg);
         },
      }
   });
}

pub fn apply() {
   if test_build() {
      crate::toast("This is a test build, so updates are off. They would replace newer local plugins");
      return;
   }
   let Some(slot) = begin("Checking for updates...") else {
      log::info!("update apply: already running");
      crate::toast("Update already in progress...");
      return;
   };
   thread::spawn(move || {
      let update = query().unwrap_or_else(|err| {
         log::info!("update apply: {err}, using the last check");
         found()
      });
      let Some(update) = update else {
         log::info!("update apply: up to date ({VERSION})");
         drop(slot);
         crate::toast("Velacord is up to date");
         return;
      };
      if let Some(version) = &update.loader
         && let Some(platform) = crate::platform()
      {
         if platform.loader_updates().in_app() {
            platform.update_loader(slot, version, &update);
            return;
         }
         let msg = format!(
            "Velacord {version} is available, {}.",
            platform.loader_update_hint()
         );
         slot.finish(Some(msg.clone()));
         crate::toast(&msg);
         return;
      }
      let mut updated_plugins = Vec::new();
      let mut failed = Vec::new();
      let mut declined = Vec::new();
      if !update.plugins.is_empty() {
         slot.step(format!(
            "Updating {} plugin{}...",
            update.plugins.len(),
            if update.plugins.len() == 1 { "" } else { "s" }
         ));
         (updated_plugins, failed, declined) = update_plugins(&update, &update.plugins, allowed);
      }

      let mut lines = Vec::new();
      if !failed.is_empty() {
         let msg = format!(
            "Couldn't update {} right now. Velacord tries again later.",
            failed.join(", ")
         );
         crate::toast(&msg);
         lines.push(msg);
      }
      if !declined.is_empty() {
         lines.push(format!(
            "Kept the current {}, Update asks again",
            declined.join(", ")
         ));
      }
      slot.finish((!lines.is_empty()).then(|| lines.join(". ")));
      if !updated_plugins.is_empty()
         && let Some(platform) = crate::platform()
      {
         platform.notify(Notice::PluginsUpdated(&updated_plugins));
      }
   });
}

fn update_plugins(
   update: &Update,
   names: &[String],
   allow: impl Fn(&str, &[Permission]) -> bool,
) -> (Vec<String>, Vec<String>, Vec<String>) {
   let mut updated = Vec::new();
   let mut failed = Vec::new();
   let mut declined = Vec::new();
   for name in names {
      let installed =
         download(name, update).and_then(|fetched| install_update(name, fetched, |adds| allow(name, adds)));
      match installed {
         Ok(Outcome::Installed) => {
            log::info!("ota updated plugin {name}");
            updated.push(name.clone());
         },
         Ok(Outcome::Declined(_)) => declined.push(name.clone()),
         Err(err) => {
            log::error!("ota update {name} failed: {err}");
            failed.push(crate::display::display_name(name));
         },
      }
   }
   forget_updated(&updated);
   (updated, failed, declined)
}

pub fn check_and_update() {
   if test_build() {
      return;
   }
   let Some(slot) = begin("Checking for updates...") else {
      log::info!("update check: already running");
      return;
   };
   let Ok(Some(update)) = query_logged() else {
      return;
   };
   let mut updated = restore_permissions(&update);
   forget_updated(&updated);
   let official = update
      .plugins
      .iter()
      .filter(|name| !update.origins.contains_key(*name) && !updated.contains(*name))
      .cloned()
      .collect::<Vec<_>>();
   if !official.is_empty() {
      slot.step(format!(
         "Updating {} plugin{}...",
         official.len(),
         if official.len() == 1 { "" } else { "s" }
      ));
      let (done, _, _) = update_plugins(&update, &official, |_, _| false);
      updated.extend(done);
   }
   drop(slot);
   if !updated.is_empty() {
      log::info!("updated on its own: {updated:?}");
      if let Some(platform) = crate::platform() {
         platform.notify(Notice::PluginsUpdated(&updated));
      }
   }
   if let Some(left) = found() {
      let seen = (left.loader.clone(), left.plugins.clone());
      let mut announced = ANNOUNCED.lock().unwrap_or_else(PoisonError::into_inner);
      if announced.as_ref() != Some(&seen) {
         *announced = Some(seen);
         drop(announced);
         announce(&left);
      }
   }
}

fn forget_updated(updated: &[String]) {
   let mut guard = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(pending) = guard.as_mut() {
      pending.plugins.retain(|name| !updated.contains(name));
      pending
         .plugin_crcs
         .retain(|name, _| !updated.contains(name));
      pending.wasm.retain(|name| !updated.contains(name));
      pending.origins.retain(|name, _| !updated.contains(name));
      if pending.loader.is_none() && pending.plugins.is_empty() {
         *guard = None;
      }
   }
}

fn restore_permissions(update: &Update) -> Vec<String> {
   if update.loader.is_some() {
      return Vec::new();
   }
   let declares = |source: &str| {
      source
         .parse::<Permissions>()
         .is_ok_and(|permissions| !permissions.declared().is_empty())
   };
   let mut restored = Vec::new();
   for name in update
      .plugins
      .iter()
      .filter(|name| !update.wasm.contains(*name) && !update.origins.contains_key(*name))
   {
      if crate::source(name).is_none_or(|source| declares(&source)) {
         continue;
      }
      let installed =
         download_plugin(name, update.plugin_crcs.get(name).copied()).and_then(|source| {
            if !declares(&source) {
               return Ok(false);
            }
            install_update(name, Fetched::Js(source), |_| false)
               .map(|outcome| matches!(outcome, Outcome::Installed))
         });
      match installed {
         Ok(true) => restored.push(name.clone()),
         Ok(false) => {},
         Err(err) => log::error!("restoring {name}'s permissions failed: {err}"),
      }
   }
   restored
}

enum Fetched {
   Js(String),
   Wasm(Vec<u8>),
}

fn download(name: &str, update: &Update) -> Result<Fetched, String> {
   let crc = update.plugin_crcs.get(name).copied();
   if let Some(origin) = update.origins.get(name) {
      let bytes = crate::repos::fetch_verified(origin).map_err(|err| err.to_string())?;
      if crate::is_wasm(&bytes) {
         return Ok(Fetched::Wasm(bytes));
      }
      return String::from_utf8(bytes)
         .map(Fetched::Js)
         .map_err(|err| format!("invalid UTF-8: {err}"));
   }
   if update.wasm.contains(name) {
      return download_component(name, crc).map(Fetched::Wasm);
   }
   download_plugin(name, crc).map(Fetched::Js)
}

fn install_update(
   name: &str,
   fetched: Fetched,
   allow: impl FnOnce(&[Permission]) -> bool,
) -> Result<Outcome, String> {
   if let Fetched::Js(source) = &fetched
      && let Some(min) = crate::Header::from(source.as_str()).min_velacord
      && outdated(&min)
   {
      return Err(format!("needs Velacord {min}, update Velacord first"));
   }
   let adds = vet(name, &fetched)?;
   if !adds.is_empty() && !allow(&adds) {
      return Ok(Outcome::Declined(adds));
   }
   let guard = crate::initial_plugins::file_lock();
   if crate::reach(name).is_none() {
      return Err(format!("{name} was uninstalled"));
   }
   crate::native::pin(name);
   match fetched {
      Fetched::Js(source) => crate::save_source_locked(name, source, true),
      Fetched::Wasm(bytes) => crate::save_wasm_locked(name, bytes),
   }
   .map_err(|err| err.to_string())?;
   drop(guard);
   crate::needs_restart(name);
   Ok(Outcome::Installed)
}

fn vet(name: &str, fetched: &Fetched) -> Result<Vec<Permission>, String> {
   let newer = match fetched {
      Fetched::Js(source) => {
         source
            .parse::<Permissions>()
            .map_err(|err| err.to_string())?
      },
      Fetched::Wasm(bytes) => crate::component_reach(name, bytes).map_err(|err| err.to_string())?,
   };
   Ok(same_reach(name, &newer))
}

fn same_reach(name: &str, newer: &Permissions) -> Vec<Permission> {
   let Some(current) = crate::reach(name) else {
      return Vec::new();
   };
   let parse = |copy: &str| {
      copy
         .parse::<Permissions>()
         .unwrap_or_else(|_| Permissions::Declared(BTreeSet::new()))
   };
   if current.declared().is_empty() && !crate::runs_wasm(name) {
      return Vec::new();
   }
   let mut added = current.widened(newer);
   if let Some(bundled) = crate::bundled_source(name) {
      let past_bundled = parse(&bundled).widened(newer);
      added.retain(|permission| past_bundled.contains(permission));
   }
   added
}

pub fn verify_loader(
   asset: &str,
   version: &str,
   bytes: &[u8],
   update: &Update,
) -> Result<(), String> {
   let marker = format!("phoenix-version:{version};");
   if !bytes
      .windows(marker.len())
      .any(|window| window == marker.as_bytes())
   {
      return Err(format!("missing version marker for {version}"));
   }
   let expected = update
      .loader_crcs
      .get(asset)
      .copied()
      .ok_or_else(|| format!("missing CRC-32 for {asset} in version.json"))?;
   check_crc(asset, expected, bytes)
}

pub fn download_plugin(name: &str, expected_crc: Option<u32>) -> Result<String, String> {
   let asset = format!("{name}.js");
   let bytes = fetch_asset(&asset)?;
   match expected_crc {
      Some(expected) => check_crc(&asset, expected, &bytes)?,
      None => check_sha(&asset, &bytes)?,
   }
   String::from_utf8(bytes).map_err(|err| format!("invalid UTF-8: {err}"))
}

fn download_component(name: &str, expected_crc: Option<u32>) -> Result<Vec<u8>, String> {
   let asset = format!("{name}.wasm");
   let expected = expected_crc.ok_or_else(|| format!("{asset}: version.json lists no CRC-32"))?;
   download_verified(&asset, crate::WASM_MAGIC, expected)
}

const STAGED: &str = "plugins.next";
const STAGED_FOR: &str = "loader";
const DOWNLOADS: usize = 8;

#[must_use]
pub fn stage_plugins(version: &str, update: &Update) -> Vec<String> {
   let Some(state) = crate::state() else {
      return vec!["runtime not started".to_owned()];
   };
   let dir = state.home.join(STAGED);
   if let Err(err) = fs::remove_dir_all(&dir)
      && err.kind() != ErrorKind::NotFound
   {
      log::error!("resetting staged plugins: {}: {err}", dir.display());
      return vec![format!("reset {}: {err}", dir.display())];
   }
   if let Err(err) = fs::create_dir_all(&dir) {
      log::error!("staging plugins: {}: {err}", dir.display());
      return vec![format!("create {}: {err}", dir.display())];
   }
   let mut failed = Vec::new();
   let downloads = crate::parallel::map(&update.plugins, DOWNLOADS, |name| download(name, update));
   for (name, download) in update.plugins.iter().zip(downloads) {
      let staged = download.and_then(|fetched| {
         let _guard = crate::initial_plugins::file_lock();
         if crate::reach(name).is_none() {
            return Err(format!("{name} was uninstalled"));
         }
         let adds = vet(name, &fetched)?;
         if !adds.is_empty() {
            return Ok(Outcome::Declined(adds));
         }
         let (file, bytes) = match &fetched {
            Fetched::Js(source) => (format!("{name}.js"), source.as_bytes()),
            Fetched::Wasm(bytes) => (format!("{name}.wasm"), bytes.as_slice()),
         };
         atomic_file::replace(&dir.join(file), bytes).map_err(|err| err.to_string())?;
         Ok(Outcome::Installed)
      });
      match staged {
         Ok(Outcome::Installed) => log::info!("staged plugin {name} for {version}"),
         Ok(Outcome::Declined(adds)) => log::info!("not staging {name}, it asks for {adds:?}"),
         Err(err) => {
            log::error!("staging {name} failed: {err}");
            failed.push(format!("{name}: {err}"));
         },
      }
   }
   if let Err(err) = atomic_file::replace(&dir.join(STAGED_FOR), version.as_bytes()) {
      log::error!("staging plugins: {err}");
      failed.push(format!("write stage marker: {err}"));
   }
   failed
}

pub fn discard_staged(home: &Path, name: &str) -> Result<(), crate::Error> {
   for extension in ["js", "wasm"] {
      let path = home.join(STAGED).join(format!("{name}.{extension}"));
      remove_if_exists(&path).map_err(crate::io_error(&path))?;
   }
   Ok(())
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
   match fs::remove_file(path) {
      Err(err) if err.kind() != ErrorKind::NotFound => Err(err),
      _ => Ok(()),
   }
}

pub fn adopt_staged(home: &Path, plugins: &Path) {
   let dir = home.join(STAGED);
   let version = match fs::read_to_string(dir.join(STAGED_FOR)) {
      Ok(version) => version,
      Err(err) if err.kind() == ErrorKind::NotFound => return,
      Err(err) => {
         log::error!("reading staged plugin version: {err}");
         return;
      },
   };
   let version = version.trim();
   if version.is_empty() || version > VERSION {
      return;
   }
   if let Err(err) = fs::create_dir_all(plugins) {
      log::error!("staged plugins: {}: {err}", plugins.display());
      return;
   }
   let entries = match fs::read_dir(&dir) {
      Ok(entries) => entries,
      Err(err) => {
         log::error!("reading staged plugins: {err}");
         return;
      },
   };
   let mut failed = false;
   for entry in entries {
      let entry = match entry {
         Ok(entry) => entry,
         Err(err) => {
            log::error!("reading staged plugin: {err}");
            failed = true;
            continue;
         },
      };
      let path = entry.path();
      let Some(component) = path.extension().and_then(|extension| {
         match extension.to_str()? {
            "js" => Some(false),
            "wasm" => Some(true),
            _ => None,
         }
      }) else {
         continue;
      };
      let moved = entry.file_type().and_then(|kind| {
         if !kind.is_file() {
            return Err(io::Error::new(ErrorKind::InvalidData, "not a regular file"));
         }
         fs::rename(&path, plugins.join(entry.file_name()))?;
         if component {
            let js = plugins.join(path.with_extension("js").file_name().unwrap_or_default());
            remove_if_exists(&js)?;
         }
         Ok(())
      });
      if let Err(err) = moved {
         failed = true;
         log::error!("staged plugin {}: {err}", path.display());
      }
   }
   if failed {
      log::warn!("some plugins staged for {version} could not be moved, keeping them for retry");
      return;
   }
   match fs::remove_dir_all(&dir) {
      Ok(()) => log::info!("moved in the plugins staged for {version}"),
      Err(err) => log::error!("cleaning up staged plugins: {err}"),
   }
}

#[cfg(test)]
mod tests {
   use std::sync::atomic::{
      AtomicUsize,
      Ordering,
   };

   use super::*;

   #[test]
   fn the_plugin_list_is_tried_again_until_it_loads() {
      let waits = [Duration::ZERO; 3];
      let mut tries = 0;
      let loaded = with_retries(&waits, || {
         tries += 1;
         if tries < 3 {
            Err("offline".to_owned())
         } else {
            Ok(tries)
         }
      });
      assert_eq!(loaded, Ok(3));
      let mut failed = 0;
      let result: Result<(), String> = with_retries(&waits, || {
         failed += 1;
         Err("offline".to_owned())
      });
      assert!(result.is_err());
      assert_eq!(failed, 4);
   }

   #[test]
   fn reads_the_loaders_kept_for_dropped_discord_builds() {
      let site: Site = serde_json::from_str(
         r#"{
            "loader": "2026.12.09.1200-abcdef0",
            "plugins": {},
            "discord_loaders": {
               "0.1.0.2498": {
                  "release": "v0.7.1",
                  "version": "2026.12.06.1934-bb475f2",
                  "crcs": { "linux-x86_64": 159649505 }
               }
            }
         }"#,
      )
      .unwrap();
      assert_eq!(
         site.discord_loaders.get("0.1.0.2498"),
         Some(&DiscordLoader {
            release: "v0.7.1".to_owned(),
            version: "2026.12.06.1934-bb475f2".to_owned(),
         })
      );
      assert_eq!(site.discord_loaders.get("2.0.100825"), None);
      let old: Site = serde_json::from_str(r#"{"loader": "1", "plugins": {}}"#).unwrap();
      assert!(old.discord_loaders.is_empty());
   }

   fn update(loader_crcs: &[(&str, u32)]) -> Update {
      Update {
         loader:      None,
         loader_crcs: loader_crcs
            .iter()
            .map(|&(name, crc)| (name.to_owned(), crc))
            .collect(),
         plugins:     Vec::new(),
         plugin_crcs: BTreeMap::new(),
         wasm:        BTreeSet::new(),
         origins:     BTreeMap::new(),
      }
   }

   fn stage_dir() -> std::path::PathBuf {
      static NEXT: AtomicUsize = AtomicUsize::new(0);
      let n = NEXT.fetch_add(1, Ordering::Relaxed);
      let stamp = std::time::SystemTime::now()
         .duration_since(std::time::UNIX_EPOCH)
         .unwrap()
         .as_nanos();
      let home = std::env::temp_dir()
         .join(format!("velacord-stage-{}-{stamp}-{n}", std::process::id()));
      fs::create_dir_all(home.join(STAGED)).unwrap();
      home
   }

   #[test]
   fn adoption_keeps_failed_files_and_retries_them() {
      let home = stage_dir();
      let stage = home.join(STAGED);
      let plugins = home.join("plugins");
      fs::create_dir_all(plugins.join("blocked.js")).unwrap();
      fs::write(stage.join(STAGED_FOR), VERSION).unwrap();
      atomic_file::replace(&stage.join("good.js"), b"good").unwrap();
      atomic_file::replace(&stage.join("blocked.js"), b"blocked").unwrap();
      fs::write(stage.join("partial.pending"), b"partial").unwrap();
      adopt_staged(&home, &plugins);
      assert_eq!(fs::read(plugins.join("good.js")).unwrap(), b"good");
      assert_eq!(fs::read(stage.join("blocked.js")).unwrap(), b"blocked");
      assert!(stage.join(STAGED_FOR).exists());
      assert!(!plugins.join("partial.pending").exists());
      fs::remove_dir(plugins.join("blocked.js")).unwrap();
      adopt_staged(&home, &plugins);
      assert_eq!(fs::read(plugins.join("blocked.js")).unwrap(), b"blocked");
      assert!(!stage.exists());
      fs::remove_dir_all(home).unwrap();
   }

   #[test]
   fn local_changes_discard_only_the_superseded_update() {
      let home = stage_dir();
      let stage = home.join(STAGED);
      let plugins = home.join("plugins");
      fs::create_dir_all(&plugins).unwrap();
      fs::write(plugins.join("edited.js"), b"local").unwrap();
      atomic_file::replace(&stage.join("edited.js"), b"older").unwrap();
      atomic_file::replace(&stage.join("other.js"), b"update").unwrap();
      atomic_file::replace(&stage.join(STAGED_FOR), VERSION.as_bytes()).unwrap();
      discard_staged(&home, "edited").unwrap();
      discard_staged(&home, "edited").unwrap();
      adopt_staged(&home, &plugins);
      assert_eq!(fs::read(plugins.join("edited.js")).unwrap(), b"local");
      assert_eq!(fs::read(plugins.join("other.js")).unwrap(), b"update");
      fs::remove_dir_all(home).unwrap();
   }

   #[test]
   fn adoption_waits_for_a_complete_compatible_stage() {
      let home = stage_dir();
      let stage = home.join(STAGED);
      let plugins = home.join("plugins");
      atomic_file::replace(&stage.join("good.js"), b"good").unwrap();
      adopt_staged(&home, &plugins);
      assert!(!plugins.exists());
      fs::write(stage.join(STAGED_FOR), "").unwrap();
      adopt_staged(&home, &plugins);
      assert!(!plugins.exists());
      fs::write(stage.join(STAGED_FOR), format!("{VERSION}z")).unwrap();
      adopt_staged(&home, &plugins);
      assert!(!plugins.exists());
      assert!(stage.join("good.js").exists());
      fs::remove_dir_all(home).unwrap();
   }

   #[test]
   fn reads_launcher_crcs() {
      let site = serde_json::from_str::<Site>(
         r#"{"loader": "1", "launcher_crcs": {"velacord-linux.sh": 42}, "plugins": {}}"#,
      )
      .unwrap();
      assert_eq!(site.launcher_crcs.get("velacord-linux.sh"), Some(&42));
      let old = serde_json::from_str::<Site>(r#"{"loader": "1", "plugins": {}}"#).unwrap();
      assert!(old.launcher_crcs.is_empty() && old.loader_crcs.is_empty());
   }

   #[test]
   fn reads_and_writes_the_channel() {
      assert_eq!(Channel::from_conf(""), Channel::Stable);
      assert_eq!(
         Channel::from_conf("onboarded=true\nchannel = prerelease\r\n"),
         Channel::Prerelease
      );
      assert_eq!(
         Channel::from_conf("channel=prerelease\nchannel=beta\n"),
         Channel::Stable
      );
      let conf = with_channel(
         "onboarded=true\nchannel=stable\nauto_update=false",
         Channel::Prerelease,
      );
      assert_eq!(
         conf,
         "onboarded=true\nauto_update=false\nchannel=prerelease\n"
      );
      assert_eq!(
         Channel::from_conf(&with_channel(&conf, Channel::Stable)),
         Channel::Stable
      );
      assert_eq!(Channel::Stable.assets(), ASSETS);
      assert_eq!(
         Channel::Prerelease.assets(),
         "https://assets.velacord.dev/prerelease/"
      );
   }

   #[test]
   fn reads_each_channels_discord_builds() {
      use crate::fetch::FetchError;
      assert_eq!(
         Channel::Stable.discord_builds(),
         "https://assets.velacord.dev/discord.json"
      );
      assert_eq!(
         Channel::Prerelease.discord_builds(),
         "https://assets.velacord.dev/prerelease/discord.json"
      );
      assert_eq!(Channel::Stable.android_builds(), DISCORD_BUILDS);
      assert_eq!(
         Channel::Prerelease.android_builds(),
         "https://assets.velacord.dev/prerelease/discord.json"
      );
      let asked = Mutex::new(Vec::new());
      let site = |missing: &'static str, status: i32| {
         let asked = &asked;
         move |url: &str| {
            asked.lock().unwrap().push(url.to_owned());
            if url == missing {
               Err(FetchError::Status {
                  url: url.to_owned(),
                  status,
               })
            } else {
               Ok(url.as_bytes().to_vec())
            }
         }
      };
      let take = || std::mem::take(&mut *asked.lock().unwrap());
      let stable = Channel::Stable.discord_builds();
      let prerelease = Channel::Prerelease.discord_builds();

      for channel in Channel::ALL {
         let url = channel.discord_builds();
         assert_eq!(
            discord_builds_with(channel, site("", 404)).unwrap(),
            url.as_bytes()
         );
         assert_eq!(take(), [url]);
      }
      let stable_url: &'static str = "https://assets.velacord.dev/discord.json";
      assert_eq!(
         discord_builds_with(Channel::Stable, site(stable_url, 404)).unwrap(),
         DISCORD_BUILDS.as_bytes()
      );
      assert_eq!(take(), [stable.clone(), DISCORD_BUILDS.to_owned()]);
      assert!(discord_builds_with(Channel::Stable, site(stable_url, 503)).is_err());
      assert_eq!(take(), [stable]);
      let prerelease_url: &'static str = "https://assets.velacord.dev/prerelease/discord.json";
      assert!(discord_builds_with(Channel::Prerelease, site(prerelease_url, 404)).is_err());
      assert_eq!(take(), [prerelease]);
   }

   #[test]
   fn tells_prerelease_builds_apart() {
      assert_eq!(
         Channel::of_version("2026.12.07.1200-abc1234"),
         Channel::Stable
      );
      assert_eq!(
         Channel::of_version("2026.12.07.1200-abc1234-pre.42"),
         Channel::Prerelease
      );
      assert_eq!(Channel::of_version("0"), Channel::Stable);
   }

   #[test]
   fn offers_older_loaders_only_across_channels() {
      let same = Channel::of_build();
      let other = if same == Channel::Stable {
         Channel::Prerelease
      } else {
         Channel::Stable
      };
      assert!(!wanted(VERSION, VERSION, same) && !wanted(VERSION, VERSION, other));
      assert!(!wanted("", VERSION, same));
      assert!(wanted("", VERSION, other));
      assert!(wanted(&format!("{VERSION}z"), VERSION, same));
   }

   #[test]
   fn offers_the_site_loader_only_to_installs_that_take_it() {
      const RUNNING: &str = "2026.12.07.1200-abc1234";
      const NEWER: &str = "2026.12.08.0900-def5678";
      const OLDER: &str = "2026.12.01.0900-0123456";
      let dev = LoaderUpdates::Development(Some(PathBuf::from("target/release/phoenix.dll")));
      let cases = [
         (LoaderUpdates::InApp, Channel::Stable, NEWER, true),
         (LoaderUpdates::InApp, Channel::Stable, OLDER, false),
         (LoaderUpdates::InApp, Channel::Stable, RUNNING, false),
         (LoaderUpdates::InApp, Channel::Prerelease, NEWER, true),
         (LoaderUpdates::InApp, Channel::Prerelease, OLDER, true),
         (LoaderUpdates::InApp, Channel::Prerelease, RUNNING, false),
         (LoaderUpdates::ByHand, Channel::Stable, NEWER, true),
         (LoaderUpdates::ByHand, Channel::Prerelease, OLDER, true),
         (LoaderUpdates::ByHand, Channel::Stable, RUNNING, false),
         (dev.clone(), Channel::Stable, NEWER, false),
         (dev.clone(), Channel::Stable, OLDER, false),
         (dev.clone(), Channel::Stable, RUNNING, false),
         (dev.clone(), Channel::Prerelease, NEWER, false),
         (dev.clone(), Channel::Prerelease, OLDER, false),
         (dev.clone(), Channel::Prerelease, RUNNING, false),
         (
            LoaderUpdates::Development(None),
            Channel::Prerelease,
            NEWER,
            false,
         ),
      ];
      for (updates, channel, site, expected) in cases {
         assert_eq!(
            offered(site, RUNNING, channel, &updates),
            expected,
            "{updates:?} on {channel:?} offered {site} over {RUNNING}"
         );
      }
      let pre = "2026.12.07.1200-abc1234-pre.42";
      assert!(!offered(
         OLDER,
         pre,
         Channel::Prerelease,
         &LoaderUpdates::InApp
      ));
      assert!(offered(OLDER, pre, Channel::Stable, &LoaderUpdates::InApp));
      assert!(!offered(OLDER, pre, Channel::Stable, &dev));
   }

   #[test]
   fn notes_development_builds() {
      assert_eq!(LoaderUpdates::InApp.development_note(), None);
      assert_eq!(LoaderUpdates::ByHand.development_note(), None);
      assert_eq!(
         LoaderUpdates::Development(None)
            .development_note()
            .as_deref(),
         Some("Development build: loader updates are off")
      );
      let note = LoaderUpdates::Development(Some(PathBuf::from("/src/target/libphoenix.so")))
         .development_note()
         .unwrap();
      assert!(note.contains("/src/target/libphoenix.so"), "{note}");
   }

   fn listed(asset: &str, bytes: &[u8]) {
      HASHES
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .insert(asset.to_owned(), crate::repos::sha256(bytes));
   }

   const NODE_KEY: [u8; 32] = [
      0xEA, 0xAD, 0x8A, 0xA4, 0x1C, 0x73, 0xD8, 0xFC, 0xBF, 0xA2, 0x14, 0x1E, 0x52, 0x21, 0x53,
      0x54, 0x98, 0x1B, 0x96, 0x2C, 0x3A, 0x20, 0xBF, 0x92, 0xFE, 0x76, 0x4E, 0xB1, 0x90, 0x93,
      0xEA, 0xB5,
   ];
   const NODE_BODY: &[u8] = b"{\"loader\":\"test\",\"plugins\":{}}\n";
   const NODE_SIG: &[u8] =
      b"JWgtrYsDq+PYMD4rs3p2mgrYelLLtcv/bJ3QFESPgOMXyPwZ0zLtTOCX//i/t6pByrSVnIBx3x44FBEXq1QJDA==\n";

   #[test]
   fn accepts_release_signatures() {
      assert!(signed_by(&[SIGNING_KEYS[0], NODE_KEY], NODE_BODY, NODE_SIG).is_ok());
   }

   #[test]
   fn rejects_changed_or_foreign_manifests() {
      let mut changed = NODE_BODY.to_vec();
      changed[11] = b'x';
      assert!(signed_by(&[NODE_KEY], &changed, NODE_SIG).is_err());
      assert!(signed_by(&SIGNING_KEYS, NODE_BODY, NODE_SIG).is_err());
      assert!(signed_by(&[NODE_KEY], NODE_BODY, b"").is_err());
      assert!(signed_by(&[NODE_KEY], NODE_BODY, b"not base64!").is_err());
      assert!(signed_by(&[NODE_KEY], NODE_BODY, b"AAAA").is_err());
   }

   #[test]
   fn release_output_verifies() {
      let Some(site) = std::env::var_os("VELACORD_RELEASE_SITE").map(PathBuf::from) else {
         return;
      };
      let body = fs::read(site.join("version.json")).unwrap();
      let signature = fs::read(site.join("version.sig")).unwrap();
      signed_by(&SIGNING_KEYS, &body, &signature).unwrap();
      let parsed = serde_json::from_slice::<Site>(&body).unwrap();
      for (name, hash) in &parsed.sha256 {
         let file = site.join("plugins").join(name);
         if file.exists() {
            assert_eq!(
               &crate::repos::sha256(&fs::read(file).unwrap()),
               hash,
               "{name}"
            );
         }
      }
      let mut changed = body.clone();
      let at = changed.len() / 2;
      changed[at] ^= 1;
      assert!(signed_by(&SIGNING_KEYS, &changed, &signature).is_err());
   }

   #[test]
   fn reads_hashes() {
      let site = serde_json::from_str::<Site>(
         r#"{"loader": "1", "plugins": {}, "sha256": {"a.wasm": "ab"}}"#,
      )
      .unwrap();
      assert_eq!(site.sha256.get("a.wasm").map(String::as_str), Some("ab"));
   }

   #[test]
   fn accepts_bytes_with_the_listed_hash() {
      listed("kept.js", b"original");
      assert!(check_sha("kept.js", b"original").is_ok());
      assert!(check_crc("kept.js", crc32fast::hash(b"original"), b"original").is_ok());
   }

   #[test]
   fn verifies_assets() {
      let script = b"#!/bin/sh\necho hi\n";
      let crc = crc32fast::hash(script);
      listed("a.sh", script);
      assert!(verify_asset("a.sh", b"#!/bin/sh", crc, script).is_ok());
      assert!(verify_asset("a.sh", b"#!/bin/sh", crc ^ 1, script).is_err());
      assert!(verify_asset("a.sh", b"MZ", crc, script).is_err());
   }

   #[test]
   fn takes_sealed_plugins_as_served() {
      let plain = b"\0asm\x0d\0\x01\0a plugin body long enough to span a block".to_vec();
      let sealed = crate::seal::seal(&plain, [3; 16]);
      let crc = crc32fast::hash(&sealed);
      listed("p.wasm", &sealed);
      assert!(verify_asset("p.wasm", crate::WASM_MAGIC, crc, &sealed).is_ok());
      assert!(verify_asset("p.wasm", crate::WASM_MAGIC, crc32fast::hash(&plain), &sealed).is_err());
      assert!(verify_asset("p.dll", b"MZ", crc, &sealed).is_err());
      assert_eq!(crate::seal::open(sealed), plain);
   }

   #[test]
   fn verifies_loaders() {
      let dll = b"MZ...phoenix-version:2026.1-abc;...";
      let crc = crc32fast::hash(dll);
      listed("phoenix-windows-x86_64.dll", dll);
      let listed = update(&[("phoenix-windows-x86_64.dll", crc)]);
      assert!(verify_loader("phoenix-windows-x86_64.dll", "2026.1-abc", dll, &listed).is_ok());
      assert!(verify_loader("phoenix-windows-x86_64.dll", "2026.2-def", dll, &listed).is_err());
      assert!(verify_loader("libphoenix-linux-x86_64.so", "2026.1-abc", dll, &listed).is_err());
      let wrong = update(&[("phoenix-windows-x86_64.dll", crc ^ 1)]);
      assert!(verify_loader("phoenix-windows-x86_64.dll", "2026.1-abc", dll, &wrong).is_err());
   }
}
