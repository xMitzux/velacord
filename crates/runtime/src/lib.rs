use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   fmt::Write as _,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Arc,
      Mutex,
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
   registry::{
      self,
      GatewayRegistry,
   },
};

use crate::permissions::Permissions;

pub mod account;
pub mod arguments;
mod atomic_file;
pub mod badge_exit;
pub mod hidden_channels;
pub mod console;
pub mod debug;
pub mod delays;
pub mod display;
pub mod discord;
pub mod favorites;
pub mod fetch;
pub mod gateway;
pub mod highlight;
pub mod initial_plugins;
pub mod installer;
pub mod js;
pub mod lists;
pub mod local;
pub mod located;
pub mod markup;
pub mod missing;
pub mod native;
pub mod own_voice;
mod parallel;
pub mod permissions;
mod platform;
mod plugin_platform;
pub mod remote;
pub mod repos;
pub mod seal;
#[path = "../../inject/src/signing.rs"]
mod signing;
pub mod store;
pub mod traffic;
pub mod update;
pub mod wasm;

pub use platform::{
   Align,
   AudioRefusal,
   BannerPicture,
   ButtonSpec,
   ButtonStyle,
   ChoiceSpec,
   CommandOutcome,
   CommandRefusal,
   Completion,
   Decoration,
   DialogSize,
   DialogSpec,
   Face,
   Gesture,
   Glyph,
   Here,
   Holding,
   IconSpec,
   Arrangement,
   Edge,
   Dock,
   FolderIcon,
   FolderRules,
   Hold,
   ImportedDesign,
   ScreenPart,
   ScreenPiece,
   ScreenPlace,
   ServerBar,
   Spot,
   Look,
   Picture,
   LookError,
   MenuEntry,
   CoverLook,
   MemoryUse,
   MenuTarget,
   MountSlot,
   NavigationRefusal,
   Notice,
   Lead,
   ListItem,
   PageEvent,
   PageKind,
   PageControl,
   PageNode,
   PageSpec,
   PanelButtonSpec,
   PanelSpec,
   Person,
   PickedEmoji,
   PickedGif,
   PickedSticker,
   Picker,
   Piece,
   Platform,
   PresenceRefusal,
   ProgressSpec,
   RecordingRefusal,
   Rendered,
   SelectEntry,
   ShareRefusal,
   ShortcutSpec,
   SliderMark,
   SoundSource,
   Space,
   StreamRefusal,
   Surfaces,
   TapModifiers,
   ZoomLens,
   TextStyle,
   ThemeInfo,
   Tweak,
   UiRefusal,
   VideoCodec,
   VoiceRefusal,
   WasmAction,
   WasmCommand,
   WasmCompletions,
   WasmDecorator,
   WasmEmojiAction,
   WasmGifAction,
   WasmStickerAction,
   WasmTab,
};

pub use plugin_platform::PluginPlatform;

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("no loaded library is one of {LIBRARIES:?}")]
   NoTarget,
   #[error("the runtime is already running")]
   AlreadyStarted,
   #[error("initial plugins: {0}")]
   PluginSetup(String),
   #[error("the runtime has not started")]
   NotStarted,
   #[error("{path}: {source}")]
   Io {
      path:   PathBuf,
      #[source]
      source: std::io::Error,
   },
   #[error("javascript: {0}")]
   Js(String),
   #[error(transparent)]
   Registry(#[from] registry::Error),
   #[error("gateway handlers' success word: {0}")]
   OkWord(String),
   #[error("{event}: the registry slot held {found:#x}, the walk read {expected:#x}")]
   SwapConflict {
      event:    String,
      expected: usize,
      found:    usize,
   },
   #[error(transparent)]
   Hook(#[from] phoenix_hook::Error),
   #[error("{url}: link a .js or .wasm file, a GitHub file or a gist over https://")]
   PluginUrl { url: String },
   #[error("{url}: this GitHub page is not a file, link the plugin's .js or .wasm file")]
   PluginGitHubPage { url: String },
   #[error("{url}: the gist has {found} .js files, link one with its #file- anchor")]
   PluginGist { url: String, found: usize },
   #[error("{name}: plugin files are .js or .wasm files")]
   PluginFile { name: String },
   #[error("{name}: the download is a web page, not a plugin")]
   PluginPage { name: String },
   #[error("{name}: the download is JSON data, not a plugin")]
   PluginData { name: String },
   #[error("{name}: this is an ES module, bundle it into a plain script (esbuild --format=iife)")]
   PluginModule { name: String },
   #[error("{name}: this is TypeScript source, install its bundled .js")]
   PluginTypeScript { name: String },
   #[error("{name}: {error}")]
   PluginSyntax {
      name:  String,
      error: js::SourceError,
   },
   #[error("{name}: the new code failed to start and was not saved: {error}")]
   PluginStart {
      name:  String,
      error: js::SourceError,
   },
   #[error(transparent)]
   Wasm(#[source] wasm::WasmError),
   #[error("{url}: the download is not UTF-8 text")]
   NotUtf8 { url: String },
   #[error("{0}")]
   Unverified(String),
   #[error(transparent)]
   Fetch(#[from] fetch::FetchError),
   #[error("update Velacord to {version} first, the site's plugins need it")]
   LoaderOutdated { version: String },
   #[error("{name} was not installed, you chose Cancel")]
   Declined { name: String },
   #[error("{url}: SHA-256 {actual} is not the {expected} the repository lists")]
   HashMismatch {
      url:      String,
      expected: String,
      actual:   String,
   },
}

pub struct State {
   pub image: Image<'static>,
   pub home:  PathBuf,
   js:        Mutex<js::Engine>,
}

static STATE: OnceLock<State> = OnceLock::new();
static PLATFORM: OnceLock<&'static dyn Platform> = OnceLock::new();
static STAFF: AtomicBool = AtomicBool::new(false);

static SAFE_MODE: AtomicBool = AtomicBool::new(false);

pub fn set_safe_mode(on: bool) {
   SAFE_MODE.store(on, Ordering::Release);
}

#[must_use]
pub fn safe_mode() -> bool {
   SAFE_MODE.load(Ordering::Acquire)
}

#[must_use]
pub fn state() -> Option<&'static State> {
   STATE.get()
}

#[must_use]
pub fn first_time(name: &str, value: &str) -> bool {
   let Some(state) = state() else {
      return false;
   };
   let path = state.home.join(format!("{name}.shown"));
   if std::fs::read_to_string(&path).is_ok_and(|shown| shown == value) {
      return false;
   }
   atomic_file::replace(&path, value.as_bytes()).is_ok()
}

#[must_use]
pub fn platform() -> Option<&'static dyn Platform> {
   PLATFORM.get().copied()
}

pub fn set_platform(platform: &'static dyn Platform) {
   let _ = PLATFORM.set(platform);
}

pub struct Plugin {
   pub name: String,
   pub code: Code,
}

pub enum Code {
   Js(String),
   Wasm(Vec<u8>),
}

pub const WASM_MAGIC: &[u8] = b"\0asm";

#[must_use]
pub fn is_wasm(bytes: &[u8]) -> bool {
   bytes.starts_with(WASM_MAGIC) || seal::is_sealed(bytes)
}

#[derive(Clone, Debug)]
pub enum PluginState {
   Unsupported { requested: bool },
   Off,
   On,
   Failed(String),
}

impl PluginState {
   const fn requested(&self) -> bool {
      match self {
         Self::Unsupported { requested } => *requested,
         state => state.is_on(),
      }
   }

   #[must_use]
   pub const fn supported(&self) -> bool {
      !matches!(self, Self::Unsupported { .. })
   }

   #[must_use]
   pub const fn is_on(&self) -> bool {
      matches!(self, Self::On | Self::Failed(_))
   }

   #[must_use]
   pub fn error(&self) -> Option<&str> {
      match self {
         Self::Failed(error) => Some(error),
         Self::Off | Self::On | Self::Unsupported { .. } => None,
      }
   }
}

#[derive(Clone, Debug)]
pub struct PluginInfo {
   pub name:        String,
   pub state:       PluginState,
   pub installed:   bool,
   pub header:      Header,
   pub settings:    Vec<Setting>,
   pub permissions: Vec<permissions::Permission>,
}

#[derive(Clone, Debug, Default)]
pub struct Header {
   pub platform:    PluginPlatform,
   pub description: Option<String>,
   pub version:     Option<String>,
   pub author:      Option<String>,
   pub default_off: bool,
   pub min_velacord: Option<String>,
   pub restart:     bool,
}

impl Header {
   fn initial_state(&self, requested: bool) -> PluginState {
      if !self.platform.supported() {
         PluginState::Unsupported { requested }
      } else if requested {
         PluginState::On
      } else {
         PluginState::Off
      }
   }
}

impl From<&str> for Header {
   fn from(source: &str) -> Self {
      let mut header = Self::default();
      for (key, value) in banner(source) {
         match key {
            "description" => header.description = Some(value.to_owned()),
            "version" => header.version = Some(value.to_owned()),
            "author" => header.author = Some(value.to_owned()),
            "platform" => {
               let targets = value.split(',').map(|target| target.trim().to_owned()).collect();
               header.platform = PluginPlatform::AnyOf(targets);
            },
            "enabled" => header.default_off = value == "false",
            "min-velacord" => header.min_velacord = Some(value.to_owned()),
            "restart" => header.restart = value != "false",
            _ => {},
         }
      }
      header
   }
}

fn banner(source: &str) -> impl Iterator<Item = (&str, &str)> {
   source
      .lines()
      .map(str::trim)
      .filter(|line| !line.is_empty())
      .map_while(|line| line.strip_prefix("//"))
      .filter_map(|comment| {
         let tag = comment.trim().strip_prefix('@')?;
         let (key, value) = tag.split_once(' ').unwrap_or((tag, ""));
         Some((key, value.trim()))
      })
}

#[derive(Clone, Debug)]
pub struct Setting {
   pub key:         String,
   pub title:       String,
   pub description: Option<String>,
   pub control:     Control,
   pub multiline:   bool,
   pub ids:         Option<IdKind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdKind {
   Users,
   Channels,
   Servers,
   Any,
}

impl IdKind {
   #[must_use]
   pub const fn noun(self) -> &'static str {
      match self {
         Self::Users => "user",
         Self::Channels => "channel",
         Self::Servers => "server",
         Self::Any => "",
      }
   }
}

#[must_use]
pub fn split_ids(text: &str) -> Vec<String> {
   let mut ids: Vec<String> = Vec::new();
   for id in text
      .split(|c: char| c == ',' || c.is_whitespace())
      .map(str::trim)
      .filter(|id| !id.is_empty())
   {
      if !ids.iter().any(|known| known == id) {
         ids.push(id.to_owned());
      }
   }
   ids
}

#[must_use]
pub fn join_ids(ids: &[String]) -> String {
   ids.join(",")
}

#[must_use]
pub fn valid_id(id: &str) -> bool {
   (15..=21).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
   Switch(bool),
   Text(String),
   Secret(String),
   Select {
      options: Vec<Choice>,
      chosen:  String,
   },
   Multi {
      options: Vec<Choice>,
      chosen:  Vec<String>,
   },
   Number(f64),
   Button,
   Notice {
      danger: bool,
   },
}

impl Control {
   #[must_use]
   pub fn pick(&self, option: usize) -> Option<Chosen> {
      match self {
         Self::Select { options, .. } => {
            options
               .get(option)
               .map(|choice| Chosen::Text(choice.value.clone()))
         },
         Self::Multi { options, chosen } => {
            let value = &options.get(option)?.value;
            let next = options
               .iter()
               .filter(|choice| chosen.contains(&choice.value) != (choice.value == *value))
               .map(|choice| choice.value.clone())
               .collect();
            Some(Chosen::List(next))
         },
         Self::Switch(_)
         | Self::Text(_)
         | Self::Secret(_)
         | Self::Number(_)
         | Self::Button
         | Self::Notice { .. } => None,
      }
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
   pub value: String,
   pub label: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum Chosen {
   Switch(bool),
   Number(f64),
   Text(String),
   List(Vec<String>),
}

pub fn try_engine() -> Option<std::sync::MutexGuard<'static, js::Engine>> {
   STATE.get()?.js.try_lock().map_or_else(
      |err| {
         match err {
            std::sync::TryLockError::Poisoned(poisoned) => Some(poisoned.into_inner()),
            std::sync::TryLockError::WouldBlock => None,
         }
      },
      Some,
   )
}

pub fn engine() -> Option<std::sync::MutexGuard<'static, js::Engine>> {
   Some(
      STATE
         .get()?
         .js
         .lock()
         .unwrap_or_else(std::sync::PoisonError::into_inner),
   )
}

#[must_use]
pub fn engine_with_plugins() -> Option<std::sync::MutexGuard<'static, js::Engine>> {
   js::any_loaded().then(engine).flatten()
}

fn after_js_hooks(
   js: discord::RequestAction,
   wasm: &[u64],
   method: &str,
   path: &str,
   body: &[u8],
) -> discord::RequestAction {
   if !wasm.is_empty() {
      return match js {
         answered @ (discord::RequestAction::Drop | discord::RequestAction::Respond { .. }) => {
            answered
         },
         discord::RequestAction::Pass => wasm::imports::intercept_request(wasm, method, path, body),
         discord::RequestAction::Replace(body) => {
            match wasm::imports::intercept_request(wasm, method, path, &body) {
               discord::RequestAction::Pass => discord::RequestAction::Replace(body),
               other => other,
            }
         },
      };
   }
   js
}

pub fn intercept_response(
   matched: Vec<u64>,
   method: String,
   path: String,
   status: i32,
   body: Vec<u8>,
   done: std::sync::mpsc::Sender<(i32, Vec<u8>)>,
) {
   let (wasm, matched) = matched
      .into_iter()
      .partition::<Vec<u64>, _>(|id| *id & wasm::OWNED != 0);
   let done = if wasm.is_empty() {
      done
   } else {
      let (js_done, js_result) = std::sync::mpsc::channel::<(i32, Vec<u8>)>();
      let (method, path) = (method.clone(), path.clone());
      wasm::session::detach(move || {
         let Ok((status, body)) = js_result.recv() else {
            return;
         };
         let _ = done.send(wasm::imports::intercept_response(
            &wasm, &method, &path, status, body,
         ));
      });
      js_done
   };
   if matched.is_empty() {
      let _ = done.send((status, body));
   } else if let Some(engine) = engine() {
      engine.intercept_response(matched, method, path, status, body, done);
   } else {
      let _ = done.send((status, body));
   }
}

fn wasm_owner(name: &str) -> Option<&'static wasm::Host> {
   wasm::host().filter(|host| host.owns(name))
}

#[must_use]
pub fn hex(bytes: &[u8]) -> String {
   bytes
      .iter()
      .fold(String::with_capacity(bytes.len() * 2), |mut hex, byte| {
         let _ = write!(hex, "{byte:02x}");
         hex
      })
}

#[must_use]
pub fn code_crc(name: &str) -> Option<u32> {
   if let Some(host) = wasm_owner(name) {
      return host.code_crc(name);
   }
   source(name).map(|source| crc32fast::hash(source.as_bytes()))
}

#[must_use]
pub fn installed_crc(name: &str) -> Option<u32> {
   if runs_wasm(name)
      && let Some(state) = STATE.get()
      && let Ok(bytes) = std::fs::read(state.plugins_dir().join(format!("{name}.wasm")))
   {
      return Some(crc32fast::hash(&bytes));
   }
   code_crc(name)
}

#[must_use]
pub fn code_sha256(name: &str) -> Option<String> {
   if let Some(host) = wasm_owner(name) {
      return host.code_sha256(name);
   }
   source(name).map(|source| repos::sha256(source.as_bytes()))
}

#[must_use]
pub fn runs_wasm(name: &str) -> bool {
   wasm_owner(name).is_some()
}

#[must_use]
pub fn reach(name: &str) -> Option<Arc<Permissions>> {
   if let Some(host) = wasm_owner(name) {
      return host.permissions(name);
   }
   let source = source(name)?;
   Some(Arc::new(
      source
         .parse::<Permissions>()
         .unwrap_or_else(|_| Permissions::Declared(BTreeSet::new())),
   ))
}

#[must_use]
pub fn memory_peak(name: &str) -> Option<usize> {
   wasm::host()?.memory_peak(name)
}

pub fn component_reach(name: &str, bytes: &[u8]) -> Result<Permissions, Error> {
   if seal::is_sealed(bytes) {
      return wasm::grants_of(name, &seal::open(bytes.to_vec())).map_err(Error::Wasm);
   }
   wasm::grants_of(name, bytes).map_err(Error::Wasm)
}

#[must_use]
pub fn wasm_intercepts_sends() -> bool {
   wasm::imports::intercepts_sends()
}

#[must_use]
pub fn wasm_on_send(text: String, channel: Option<&str>) -> Option<String> {
   wasm::imports::on_send(text, channel)
}

#[must_use]
pub fn wasm_decorates(decoration: Decoration) -> bool {
   wasm::decorations::active(decoration)
}

#[must_use]
pub fn wasm_decorate(decoration: Decoration, id: u64) -> Vec<Rendered> {
   wasm::decorations::render(decoration, id)
}

#[must_use]
pub fn wasm_decorate_tried(decoration: Decoration, id: u64) -> (Vec<Rendered>, bool) {
   wasm::decorations::render_tried(decoration, id)
}

#[must_use]
pub fn wasm_decorate_with(decorator: u64, id: u64) -> Option<Rendered> {
   wasm::decorations::render_one(decorator, id)
}

#[must_use]
pub fn wasm_action_asked(action: u64, message: &str) -> Option<bool> {
   wasm::actions::asked(action, message)
}

#[must_use]
pub fn wasm_menu_asked(action: u64, target: MenuTarget, id: u64) -> Option<bool> {
   wasm::actions::menu_asked(action, target, id)
}

#[must_use]
pub fn wasm_menu_children(action: u64, target: MenuTarget, id: u64) -> Option<Vec<ChoiceSpec>> {
   wasm::actions::menu_children(action, target, id)
}

#[must_use]
pub fn wasm_emoji_pick(emoji: u64, channel: Option<u64>) -> Option<String> {
   wasm::picks::emoji(emoji, channel)
}

#[must_use]
pub fn wasm_sticker_pick(sticker: u64, channel: Option<u64>) -> bool {
   wasm::picks::sticker(sticker, channel)
}

#[must_use]
pub fn wasm_single_taps() -> bool {
   wasm::actions::single_taps()
}

pub fn wasm_single_tap(message: &str) -> bool {
   wasm::actions::single_tapped(message)
}

#[must_use]
pub fn wasm_double_tap(message: &str, modifiers: Option<TapModifiers>) -> Option<Gesture> {
   wasm::actions::double_tapped(message, modifiers)
}

#[must_use]
pub fn wasm_voice_join(channel: u64) -> bool {
   wasm::actions::voice_join(channel)
}

pub fn wasm_page_event(page: u64, event: PageEvent) {
   wasm::pages::event(page, event);
}

pub fn wasm_tab_opened(tab: u64, user: u64) {
   wasm::tabs::opened(tab, user);
}

pub fn wasm_place_moved() {
   wasm::moves::moved();
}

pub fn wasm_button_pressed(id: u64) {
   wasm::imports::pressed(id);
}

pub fn wasm_dm_event(event: lists::DmEvent) {
   if let Some(host) = wasm::host() {
      host.dm_event(event);
   }
}

pub fn wasm_submitted(id: u64, text: String) {
   wasm::imports::submitted(id, text);
}

#[must_use]
pub fn wasm_slots(plugin: &str) -> Vec<MountSlot> {
   wasm::imports::slots(plugin)
}

#[must_use]
pub fn wasm_slot_press(plugin: &str, slot: MountSlot) -> bool {
   wasm::imports::press_slot(plugin, slot)
}

pub fn wasm_action_press(action: u64, child: Option<u32>, message: &str) {
   wasm::actions::press(action, child, message);
}

pub fn wasm_menu_press(action: u64, child: Option<u32>, target: MenuTarget, id: u64) {
   wasm::actions::menu_press(action, child, target, id);
}

pub fn wasm_gif_press(action: u64, gif: PickedGif) {
   wasm::actions::gif_press(action, gif);
}

pub fn wasm_emoji_press(action: u64, emoji: PickedEmoji) {
   wasm::actions::emoji_press(action, emoji);
}

pub fn wasm_sticker_press(action: u64, sticker: PickedSticker) {
   wasm::actions::sticker_press(action, sticker);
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

#[must_use]
pub fn plugins() -> Vec<PluginInfo> {
   let mut plugins = engine().map_or_default(|engine| engine.plugins());
   if let Some(host) = wasm::host() {
      plugins.extend(host.plugins());
      plugins.sort_by(|left, right| left.name.cmp(&right.name));
   }
   plugins
}

#[must_use]
pub fn staff_enabled() -> bool {
   STAFF.load(Ordering::Acquire)
}

pub fn set_staff_enabled(enabled: bool) {
   STAFF.store(enabled, Ordering::Release);
   if let Some(engine) = engine() {
      engine.save_choices();
   }
}

#[must_use]
pub fn remote_shell_enabled() -> bool {
   remote::enabled()
}

pub fn set_remote_shell_flag(enabled: bool) {
   remote::set_flag(enabled);
}

pub fn set_remote_shell_enabled(enabled: bool) {
   remote::set_enabled(enabled);
   if let Some(engine) = engine() {
      engine.save_choices();
   }
}

pub fn evaluate_capture(code: &str) -> Result<String, String> {
   log::info!("> {code}");
   let result = engine().map(|engine| engine.evaluate(code));
   match result {
      Some(Ok(result)) => {
         log::info!("{result}");
         Ok(result)
      },
      Some(Err(err)) => {
         let message = err.to_string();
         log::error!("{message}");
         Err(message)
      },
      None => {
         let message = "the runtime is not running".to_owned();
         log::error!("{message}");
         Err(message)
      },
   }
}

pub fn set_enabled(name: &str, enabled: bool) {
   let _ = try_set_enabled(name, enabled);
}

#[derive(Debug, flub::Error)]
pub enum ToggleError {
   #[error("plugin not found")]
   Missing,
   #[error("Unsupported on this platform")]
   Unsupported,
}

fn try_set_enabled(name: &str, enabled: bool) -> Result<(), ToggleError> {
   if let Some(host) = wasm_owner(name) {
      host.set_enabled(name, enabled)?;
      save_choices();
   } else {
      engine()
         .ok_or(ToggleError::Missing)?
         .set_enabled(name, enabled)?;
   }
   needs_restart(name);
   plugins_changed();
   Ok(())
}

fn plugins_changed() {
   badge_exit::check();
   if let Some(platform) = platform() {
      platform.plugins_changed();
   }
}

pub fn set_setting(plugin: &str, key: &str, value: Chosen) {
   needs_restart(plugin);
   if let Some(host) = wasm_owner(plugin) {
      host.set_setting(plugin, key, value);
      save_choices();
      return;
   }
   if let Some(engine) = engine() {
      engine.set_setting(plugin, key, value);
   }
}

static RESTART_PENDING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn needs_restart(name: &str) {
   if plugins()
      .iter()
      .any(|plugin| plugin.name == name && plugin.header.restart)
   {
      request_restart(name);
   }
}

pub fn request_restart(name: &str) {
   RESTART_PENDING
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .insert(name.to_owned());
}

#[must_use]
pub fn restart_pending() -> Vec<String> {
   RESTART_PENDING
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .iter()
      .cloned()
      .collect()
}

pub fn cancel_restart(name: &str) {
   RESTART_PENDING
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .remove(name);
}

pub fn offer_pending_restart() {
   let names = std::mem::take(
      &mut *RESTART_PENDING
         .lock()
         .unwrap_or_else(std::sync::PoisonError::into_inner),
   );
   if names.is_empty() {
      return;
   }
   let names = names
      .iter()
      .map(|name| display::display_name(name))
      .collect::<Vec<_>>()
      .join(", ");
   std::thread::spawn(move || {
      let Some(platform) = platform() else {
         return;
      };
      let picked = platform.choose(
         Some("Restart Discord?"),
         Some(&format!(
            "Your changes to {names} apply after Discord restarts."
         )),
         &[
            ChoiceSpec::new("Restart Now", false),
            ChoiceSpec::new("Later", false),
         ],
      );
      if matches!(picked, Ok(Some(0)))
         && let Err(err) = platform.restart()
      {
         log::error!("restart for {names}: {err:?}");
      }
   });
}

pub fn press(plugin: &str, key: &str) {
   if let Some(host) = wasm_owner(plugin) {
      host.press(plugin, key);
      return;
   }
   if let Some(engine) = engine() {
      engine.press(plugin, key);
   }
}

fn save_choices() {
   if let Some(engine) = engine() {
      engine.save_choices();
   }
}

pub fn evaluate(code: &str) {
   log::info!("> {code}");
   let result = engine().map(|engine| engine.evaluate(code));
   match result {
      Some(Ok(result)) => log::info!("{result}"),
      Some(Err(err)) => log::error!("{err}"),
      None => log::error!("the runtime is not running"),
   }
}

pub fn install(url: &str) -> Result<installer::Installed, Error> {
   let (download, name) = match installer::parse(url)? {
      installer::Link::File { url, name } => (url, name),
      installer::Link::Gist { id, anchor } => installer::gist(url, &id, anchor.as_deref())?,
   };
   let bytes = fetch::get(&download)?;
   add(name, bytes, &download, None)
}

pub fn install_file(file: &str, bytes: Vec<u8>) -> Result<installer::Installed, Error> {
   let name = installer::name_of(file, &[file], None).map_err(|err| {
      match err {
         Error::PluginUrl { .. } => {
            Error::PluginFile {
               name: file.to_owned(),
            }
         },
         other => other,
      }
   })?;
   add(name, bytes, file, None)
}

pub(crate) fn add(
   name: String,
   bytes: Vec<u8>,
   origin: &str,
   repo: Option<&str>,
) -> Result<installer::Installed, Error> {
   consent(&name, &bytes, origin, repo)?;
   add_verified(name, bytes, origin, repo)
}

fn consent(name: &str, bytes: &[u8], origin: &str, repo: Option<&str>) -> Result<(), Error> {
   let reach = if is_wasm(bytes) {
      component_reach(name, bytes)?
   } else if let Ok(source) = std::str::from_utf8(bytes) {
      source
         .parse::<Permissions>()
         .map_err(|err| Error::Unverified(format!("{name}: {err}")))?
   } else {
      return Ok(());
   };
   let from = repo.map_or_else(|| origin.to_owned(), repos::label);
   let asks = reach.declared();
   let access = if asks.is_empty() {
      "Nothing beyond the basics. It can still add buttons, menus and settings to Discord."
         .to_owned()
   } else {
      asks
         .iter()
         .map(|permission| format!("- {}: {}", permission.label(), permission.summary()))
         .collect::<Vec<_>>()
         .join("\n")
   };
   let message = format!(
      "{name} is not from the official Velacord catalog, so nobody at Velacord has checked its \
       code.\n\nFrom: {from}\n\nWhat it can do:\n{access}\n\nInstall it only if you trust \
       where it comes from."
   );
   let picked = platform().map(|platform| {
      platform.choose(
         Some(&format!("Install {name}?")),
         Some(&message),
         &[
            ChoiceSpec::new("Install", true),
            ChoiceSpec::new("Cancel", false),
         ],
      )
   });
   let logged = from
      .split_once("://")
      .map_or(from.as_str(), |(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""));
   log::info!("install {name} from {logged}: asks for {asks:?}, picked {picked:?}");
   if matches!(picked, Some(Ok(Some(0)))) {
      Ok(())
   } else {
      Err(Error::Declined {
         name: name.to_owned(),
      })
   }
}

pub(crate) fn add_verified(
   name: String,
   bytes: Vec<u8>,
   origin: &str,
   repo: Option<&str>,
) -> Result<installer::Installed, Error> {
   native::forget(&name);
   let previous = plugins().into_iter().find(|plugin| plugin.name == name);
   if is_wasm(&bytes) {
      {
         let plain = seal::open(bytes.clone());
         let replaced = installer::Replaced::of(previous.as_ref(), wasm::version_of(&plain));
         save_wasm(&name, bytes)?;
         repos::record(&name, repo);
         needs_restart(&name);
         return Ok(installer::Installed { name, replaced });
      }
   }
   let source = String::from_utf8(bytes).map_err(|_| {
      Error::NotUtf8 {
         url: origin.to_owned(),
      }
   })?;
   installer::check(&name, &source)?;
   let replaced = installer::Replaced::of(previous.as_ref(), Header::from(source.as_str()).version);
   save_source(&name, source)?;
   repos::record(&name, repo);
   needs_restart(&name);
   Ok(installer::Installed { name, replaced })
}

pub fn save_wasm(name: &str, bytes: Vec<u8>) -> Result<(), Error> {
   let _guard = initial_plugins::file_lock();
   save_wasm_locked(name, bytes)
}

fn save_wasm_locked(name: &str, bytes: Vec<u8>) -> Result<(), Error> {
   let state = STATE.get().ok_or(Error::NotStarted)?;
   let host = wasm::host().ok_or(Error::Wasm(wasm::WasmError::NotStarted))?;
   let dir = state.plugins_dir();
   let file = dir.join(format!("{name}.wasm"));
   let pending = dir.join(format!(".{name}.pending"));
   let plain = seal::open(bytes.clone());
   let checked = host.check(name, &plain).map_err(Error::Wasm)?;
   let choices = wasm::choices(&state.choices_path(), name).map_err(Error::Wasm)?;
   std::fs::create_dir_all(&dir).map_err(io_error(&dir))?;
   atomic_file::replace(&pending, &bytes).map_err(io_error(&pending))?;
   if let Some(mut engine) = engine() {
      engine.hand_over(name);
   }
   host.load_checked(name, choices, checked, state.storage_path(name));
   plugins_changed();
   std::fs::rename(&pending, &file).map_err(io_error(&file))?;
   let js = dir.join(format!("{name}.js"));
   if js.exists() {
      std::fs::remove_file(&js).map_err(io_error(&js))?;
   }
   update::discard_staged(&state.home, name)
}

pub fn save_source(name: &str, source: String) -> Result<(), Error> {
   let _guard = initial_plugins::file_lock();
   save_source_locked(name, source, true)
}

fn save_source_locked(name: &str, source: String, enable_new: bool) -> Result<(), Error> {
   let state = STATE.get().ok_or(Error::NotStarted)?;
   let dir = state.plugins_dir();
   let file = dir.join(format!("{name}.js"));
   let pending = dir.join(format!(".{name}.pending"));
   let write = || {
      std::fs::create_dir_all(&dir)?;
      let mut handle = std::fs::File::create(&pending)?;
      std::io::Write::write_all(&mut handle, source.as_bytes())?;
      handle.sync_all()
   };
   write().map_err(io_error(&pending))?;
   let started = engine().map_or(Ok(()), |mut engine| {
      engine.install(name, source, enable_new)
   });
   if let Err(error) = started {
      let _ = std::fs::remove_file(&pending);
      return Err(Error::PluginStart {
         name: name.to_owned(),
         error,
      });
   }
   plugins_changed();
   std::fs::rename(&pending, &file).map_err(io_error(&file))?;
   if let Some(host) = wasm_owner(name) {
      host.unload(name);
      let component = dir.join(format!("{name}.wasm"));
      match std::fs::remove_file(&component) {
         Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            return Err(io_error(&component)(err));
         },
         _ => {},
      }
   }
   update::discard_staged(&state.home, name)
}

#[must_use]
pub fn source(name: &str) -> Option<String> {
   engine()?.source(name)
}

#[must_use]
pub fn bundled_source(name: &str) -> Option<String> {
   engine()?.bundled(name)
}

#[must_use]
pub fn ships(name: &str) -> bool {
   if wasm::host().is_some_and(|host| host.ships(name)) {
      return true;
   }
   engine().is_some_and(|engine| engine.ships(name))
}

#[must_use]
pub fn bundled(name: &str) -> Option<Code> {
   if let Some(bytes) = wasm::host().and_then(|host| host.bundled(name)) {
      return Some(Code::Wasm(bytes.to_vec()));
   }
   bundled_source(name).map(Code::Js)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Uninstalled {
   Removed,
   RestoredBundled,
}

pub fn uninstall(name: &str) -> Result<Uninstalled, Error> {
   needs_restart(name);
   let uninstalled = remove_installed(name);
   plugins_changed();
   uninstalled
}

fn remove_installed(name: &str) -> Result<Uninstalled, Error> {
   let _guard = initial_plugins::file_lock();
   let state = STATE.get().ok_or(Error::NotStarted)?;
   initial_plugins::finish_pending(&state.home, name)?;
   update::discard_staged(&state.home, name)?;
   native::forget(name);
   if let Some(host) = wasm_owner(name) {
      host.let_tidy_up(name);
      let file = state.plugins_dir().join(format!("{name}.wasm"));
      std::fs::remove_file(&file).map_err(io_error(&file))?;
      repos::record(name, None);
      host.unload(name);
      let Some(bundled) = host.bundled(name) else {
         return Ok(Uninstalled::Removed);
      };
      let choices = wasm::choices(&state.choices_path(), name).map_err(Error::Wasm)?;
      host
         .load(name, bundled.to_vec(), choices)
         .map_err(Error::Wasm)?;
      return Ok(Uninstalled::RestoredBundled);
   }
   let file = state.plugins_dir().join(format!("{name}.js"));
   std::fs::remove_file(&file).map_err(io_error(&file))?;
   repos::record(name, None);
   Ok(engine().map_or(Uninstalled::Removed, |mut engine| engine.uninstall(name)))
}

pub fn reload(name: &str) {
   if let Some(host) = wasm_owner(name) {
      host.reload(name);
      return;
   }
   if let Some(mut engine) = engine() {
      engine.reload(name);
   }
}

pub fn reload_all() {
   let names = plugins()
      .into_iter()
      .filter(|plugin| plugin.state.is_on())
      .map(|plugin| plugin.name)
      .collect::<Vec<_>>();
   for name in names {
      if !reload_from_disk(&name) {
         reload(&name);
      }
   }
}

fn reload_from_disk(name: &str) -> bool {
   let (Some(state), Some(host)) = (STATE.get(), wasm::host()) else {
      return false;
   };
   let file = state.plugins_dir().join(format!("{name}.wasm"));
   let Ok(bytes) = std::fs::read(&file) else {
      return false;
   };
   let plain = seal::open(bytes);
   if host.runs(name, &plain).unwrap_or(true) {
      return false;
   }
   let _guard = initial_plugins::file_lock();
   let checked = match host.check(name, &plain) {
      Ok(checked) => checked,
      Err(err) => {
         log::error!("reload {name}: the file on disk does not load: {err}");
         return false;
      },
   };
   let Ok(choices) = wasm::choices(&state.choices_path(), name) else {
      return false;
   };
   if let Some(mut engine) = engine() {
      engine.hand_over(name);
   }
   host.load_checked(name, choices, checked, state.storage_path(name));
   plugins_changed();
   log::info!("reload {name}: loaded the changed file from disk");
   true
}

pub fn target() -> Result<Image<'static>, Error> {
   let mut images = unsafe { Image::loaded() };
   let at = LIBRARIES
      .iter()
      .find_map(|name| images.iter().position(|image| image.file_name() == *name));
   #[cfg(windows)]
   let at = at.or_else(|| (!images.is_empty()).then_some(0));
   at.map(|at| images.swap_remove(at)).ok_or(Error::NoTarget)
}

pub fn hook(image: &Image<'static>) -> Result<&'static GatewayRegistry, Error> {
   hook_walked(image, GatewayRegistry::locate(image)?)
}

pub fn hook_walked(
   image: &Image<'static>,
   walked: GatewayRegistry,
) -> Result<&'static GatewayRegistry, Error> {
   log::info!("gateway registry: {} events", walked.iter().count());
   gateway::swap(image, walked)
}

pub struct Started {
   pub target:  String,
   pub build:   Option<BuildId>,
   pub plugins: Vec<String>,
}

pub fn start(
   platform: &'static dyn Platform,
   home: PathBuf,
   bundled: Vec<Plugin>,
) -> Result<Started, Error> {
   let image = target()?;
   let registry = hook(&image)?;
   start_hooked(platform, image, registry, home, bundled)
}

pub fn start_hooked(
   platform: &'static dyn Platform,
   image: Image<'static>,
   registry: &'static GatewayRegistry,
   home: PathBuf,
   bundled: Vec<Plugin>,
) -> Result<Started, Error> {
   set_platform(platform);
   let engine = js::Engine::new(registry)?;
   let state = State {
      image,
      home,
      js: Mutex::new(engine),
   };
   STATE.set(state).map_err(|_| Error::AlreadyStarted)?;
   let state = STATE.get().expect("STATE was set above");

   let first_run = !state.choices_path().exists();
   platform.before_plugins(&state.home);
   let (mut js, mut components) = (Vec::new(), BTreeMap::new());
   for Plugin { name, code } in bundled {
      match code {
         Code::Js(source) => js.push((name, source)),
         Code::Wasm(bytes) => {
            components.insert(name, seal::open(bytes));
         },
      }
   }
   js.retain(|(name, _)| !components.contains_key(name));
   #[allow(unused_mut, reason = "iOS has no wasm plugins to add")]
   let mut plugins = js::load_plugins(state, js)?;
   match wasm::start(&state.home) {
      Ok(host) => {
         plugins.extend(host.load_installed(
            &state.plugins_dir(),
            &state.choices_path(),
            components,
         ));
      },
      Err(err) => log::error!("wasm plugins are off: {err}"),
   }
   platform.started(first_run, &plugins);
   Ok(Started {
      target: state.image.path.clone(),
      build: state.image.build_id,
      plugins,
   })
}

impl State {
   pub fn storage_path(&self, plugin: &str) -> PathBuf {
      self.home.join("storage").join(format!("{plugin}.json"))
   }

   pub fn choices_path(&self) -> PathBuf {
      self.home.join("plugins.json")
   }

   pub fn recordings_path(&self) -> PathBuf {
      self.home.join("recordings-folder.txt")
   }

   pub fn files_dir(&self) -> PathBuf {
      FILES.get().cloned().unwrap_or_else(|| {
         self
            .home
            .parent()
            .map_or_else(|| self.home.clone(), Path::to_path_buf)
      })
   }

   pub fn plugins_dir(&self) -> PathBuf {
      self.home.join("plugins")
   }
}

static FILES: OnceLock<PathBuf> = OnceLock::new();

pub fn set_files_dir(dir: PathBuf) {
   let _ = FILES.set(dir);
}

fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
   move |source| {
      Error::Io {
         path: path.to_owned(),
         source,
      }
   }
}

#[cfg(test)]
mod consent_tests {
   use super::*;

   #[test]
   fn installs_from_outside_the_catalog_need_a_yes() {
      let source = b"// @name Probe\n// @permissions hooks\n".to_vec();
      assert!(matches!(
         consent("probe", &source, "probe.js", None),
         Err(Error::Declined { .. })
      ));
   }

   #[test]
   fn unknown_permissions_are_refused_before_asking() {
      let source = b"// @permissions everything\n".to_vec();
      assert!(matches!(
         consent("probe", &source, "probe.js", None),
         Err(Error::Unverified(_))
      ));
   }
}
