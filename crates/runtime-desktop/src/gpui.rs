use std::{
   cell::Cell,
   collections::HashSet,
   ffi::c_void,
   mem::MaybeUninit,
   ptr,
   slice,
   str,
   sync::{
      Arc,
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use phoenix_runtime::update::{
   self,
   Listed,
};
use phoenix_sigs::{
   layout,
   locate::{
      self,
      gpui::Gpui,
      gpui_layout::{
         GpuiLayout,
         StyleOffsets,
         TextLine,
      },
      select,
      settings::Push,
      svg::{
         SvgBuilders,
         svg_builders,
      },
   },
};

mod catalog;
mod chrome;
mod general;
pub mod hosted;
mod markup;
mod page;
mod people;
mod plugin_page;
mod plugins;
mod seen;
mod themes;
mod words;

use crate::sret_wrap;

#[repr(C)]
pub struct SharedString {
   pub tag: u8,
   _pad:    [u8; 7],
   pub ptr: *const u8,
   pub len: usize,
}

impl SharedString {
   pub const STATIC: u8 = 0x18;
   pub const ARC: u8 = 0x19;

   pub const fn from_static(s: &'static str) -> Self {
      Self {
         tag:  Self::STATIC,
         _pad: [0; 7],
         ptr:  s.as_ptr(),
         len:  s.len(),
      }
   }

   pub fn from_str(s: &str) -> Self {
      let Some(sym) = SYMBOLS.get() else {
         return Self::from_static(intern(s));
      };
      let inner = unsafe { (sym.alloc_or_oom)(8, (16 + s.len()).next_multiple_of(8)) };
      if inner.is_null() {
         return Self::from_static(intern(s));
      }
      unsafe {
         inner.cast::<[usize; 2]>().write_unaligned([1, 1]);
         ptr::copy_nonoverlapping(s.as_ptr(), inner.add(16), s.len());
      }
      Self {
         tag:  Self::ARC,
         _pad: [0; 7],
         ptr:  inner.cast_const(),
         len:  s.len(),
      }
   }
}

static INTERNED: LazyLock<Mutex<HashSet<&'static str>>> =
   LazyLock::new(|| Mutex::new(HashSet::new()));

pub fn intern_str(s: &str) -> &'static str {
   intern(s)
}

fn intern(s: &str) -> &'static str {
   let mut set = INTERNED.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(&existing) = set.get(s) {
      return existing;
   }
   let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
   set.insert(leaked);
   leaked
}

#[repr(C, align(16))]
pub struct Scratch<const N: usize>([u8; N]);

impl<const N: usize> Scratch<N> {
   pub const fn zeroed() -> Self {
      Self([0; N])
   }

   pub const fn as_ptr(&self) -> *const u8 {
      self.0.as_ptr()
   }

   pub const fn bytes(&self) -> &[u8; N] {
      &self.0
   }

   pub const fn as_mut_ptr(&mut self) -> *mut u8 {
      self.0.as_mut_ptr()
   }

   pub fn put<T>(&mut self, at: usize, value: T) {
      if at + size_of::<T>() <= N {
         unsafe {
            self
               .0
               .as_mut_ptr()
               .add(at)
               .cast::<T>()
               .write_unaligned(value);
         }
      }
   }
}

pub type RawDiv = Scratch<{ layout::DIV_CAP }>;
type RawSwitch = Scratch<{ layout::SCRATCH_CAP }>;
pub type ElementIdBuf = Scratch<0x30>;
pub type RawButton = Scratch<{ layout::SCRATCH_CAP }>;

#[repr(C, align(8))]
pub struct RawAnyElement(pub(crate) [u8; layout::ANY_ELEMENT]);

#[repr(C)]
pub struct RcInner {
   strong:    usize,
   weak:      usize,
   action_id: u64,
}

pub fn pinned_rc_u64(value: u64) -> *mut RcInner {
   Box::into_raw(Box::new(RcInner {
      strong:    usize::MAX / 4,
      weak:      usize::MAX / 4,
      action_id: value,
   }))
}

#[repr(C)]
pub struct RcFnVtbl {
   pub drop_in_place: *const c_void,
   pub size:          usize,
   pub align:         usize,
   pub call_once:     *const c_void,
   pub call_mut:      *const c_void,
   pub call:          *const c_void,
   pub extra:         *const c_void,
}

impl RcFnVtbl {
   pub const fn sized(call: *const c_void, size: usize, align: usize) -> Self {
      Self {
         drop_in_place: ptr::null(),
         size,
         align,
         call_once: call,
         call_mut: call,
         call,
         extra: ptr::null(),
      }
   }

   pub const fn for_u64(call: *const c_void) -> Self {
      Self::sized(call, size_of::<u64>(), align_of::<u64>())
   }

   pub const fn zst(call: *const c_void) -> Self {
      Self {
         drop_in_place: noop_drop as *const c_void,
         ..Self::sized(call, 0, 1)
      }
   }
}

unsafe impl Sync for RcFnVtbl {}
unsafe impl Send for RcFnVtbl {}

static SWITCH_FN_VTBL: RcFnVtbl = RcFnVtbl::for_u64(switch_callback as *const c_void);
static BUTTON_FN_VTBL: RcFnVtbl = RcFnVtbl::for_u64(button_callback as *const c_void);
static SELECT_FN_VTBL: RcFnVtbl = RcFnVtbl::for_u64(select_callback as *const c_void);

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum BtnVariant {
   Primary   = 0,
   Secondary = 1,
   Critical  = 3,
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum BtnSize {
   Small  = 1,
   Medium = 2,
}

pub const W_FULL: u64 = 0x3F80_0000_0000_0002;

pub fn gpui_px(px: f32) -> u64 {
   u64::from(px.to_bits()) << 32
}

pub fn gpui_rems(rems: f32) -> u64 {
   (u64::from(rems.to_bits()) << 32) | 1
}

pub fn zoomed(px: f32) -> u64 {
   gpui_rems(px / 16.0)
}

pub fn fraction(f: f32) -> u64 {
   (u64::from(f.to_bits()) << 32) | 2
}

const CURSOR_POINTING_HAND: u8 = 5;
const POSITION_ABSOLUTE: u8 = 1;

static PRESS_VTBL: RcFnVtbl = RcFnVtbl::zst(element_press as *const c_void);

pub const unsafe extern "C" fn noop_drop(_data: *mut u8) {}

unsafe fn element_press(
   data: *const u8,
   _event: *mut u8,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase == crate::modal::PHASE_BUBBLE
         && crate::modal::hovered(hitbox, window)
         && let Some(action) = lookup_action((data as u64).wrapping_sub(1))
      {
         run(action, window.cast_mut().cast(), app.cast());
         crate::settings::refresh();
      }
   });
}
type DivNewFn = unsafe extern "C" fn(*mut RawDiv, *const c_void) -> *mut RawDiv;
type DivMutFn = unsafe extern "C" fn(*mut RawDiv, *mut RawDiv) -> *mut RawDiv;
type DivStyleMutFn = unsafe extern "C" fn(*mut RawDiv) -> *mut u8;
type DivChildDivFn = unsafe extern "C" fn(*mut RawDiv, *mut RawDiv, *mut RawDiv) -> *mut RawDiv;
type DivChildBtnFn = unsafe extern "C" fn(*mut RawDiv, *mut RawDiv, *mut RawButton) -> *mut RawDiv;
type DivIntoAnyFn = unsafe extern "C" fn(*mut RawAnyElement, *mut RawDiv) -> *mut RawAnyElement;
type DivPushAnyFn = unsafe extern "C" fn(*mut c_void, *mut RawAnyElement);
type StrIntoAnyFn =
   unsafe extern "C" fn(*mut RawAnyElement, *mut SharedString) -> *mut RawAnyElement;
type TextBlockFn =
   unsafe extern "C" fn(*mut RawDiv, *const SharedString, *const SharedString) -> *mut RawDiv;
type SwitchNewFn = unsafe extern "C" fn(*mut RawSwitch, *const u8, usize, u8) -> *mut RawSwitch;
type SwitchIntoDivFn = unsafe extern "C" fn(*mut RawDiv, *mut RawSwitch) -> *mut RawDiv;
type ButtonNewFn =
   unsafe extern "C" fn(*mut RawButton, *const u8, usize, *const SharedString) -> *mut RawButton;
type ActionRowFn = unsafe extern "C" fn(
   *mut RawDiv,
   *const SharedString,
   *const SharedString,
   *mut RawButton,
) -> *mut RawDiv;
type AllocOrOomFn = unsafe extern "C" fn(usize, usize) -> *mut u8;
#[cfg(x86_desktop)]
type StyleDefaultFn = unsafe extern "C" fn(*mut u8) -> *mut u8;

struct GpuiSymbols {
   caller_loc:       *const c_void,
   div_new:          DivNewFn,
   div_flex:         DivMutFn,
   div_flex_col:     DivMutFn,
   div_style_mut:    DivStyleMutFn,
   div_child_div:    DivChildDivFn,
   div_child_button: DivChildBtnFn,
   div_into_any:     DivIntoAnyFn,
   div_into_any_raw: usize,
   div_push_any:     Option<DivPushAnyFn>,
   str_into_any:     Option<StrIntoAnyFn>,
   text_block:       TextBlockFn,
   switch_new:       SwitchNewFn,
   switch_into_div:  SwitchIntoDivFn,
   button_new:       ButtonNewFn,
   action_row:       ActionRowFn,
   alloc_or_oom:     AllocOrOomFn,
   #[cfg(x86_desktop)]
   hover_style:      Option<(usize, Option<StyleDefaultFn>)>,
   layout:           GpuiLayout,
}

unsafe impl Send for GpuiSymbols {}
unsafe impl Sync for GpuiSymbols {}

static SYMBOLS: OnceLock<GpuiSymbols> = OnceLock::new();

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
   Plugins,
   Themes,
   Catalog,
   General,
   Updater,
}

impl Tab {
   pub(crate) const ALL: [Self; 5] = [
      Self::General,
      Self::Plugins,
      Self::Themes,
      Self::Catalog,
      Self::Updater,
   ];

   pub(crate) const fn title(self) -> &'static str {
      match self {
         Self::General => "Velacord",
         Self::Plugins => "Plugins",
         Self::Themes => "Themes",
         Self::Catalog => "Plugin Catalog",
         Self::Updater => "Updater",
      }
   }

   pub(crate) fn shown(self) -> bool {
      self != Self::Themes || crate::looks::themes_shown()
   }

   fn or_general(self) -> Self {
      if self.shown() { self } else { Self::General }
   }

   pub(crate) const fn id(self) -> &'static str {
      match self {
         Self::General => "velacord-settings",
         Self::Plugins => "velacord-plugins",
         Self::Themes => "velacord-themes",
         Self::Catalog => "velacord-catalog",
         Self::Updater => "velacord-updater",
      }
   }
}

pub fn selected_tab() -> Tab {
   UI_STATE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .tab
      .or_general()
}

pub fn select_tab(tab: Tab) {
   UI_STATE.lock().unwrap_or_else(PoisonError::into_inner).tab = tab;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PluginFilter {
   All,
   Enabled,
   Disabled,
   Unavailable,
   New,
   Yours,
}

#[derive(Clone)]
struct UiState {
   tab:                 Tab,
   filter:              PluginFilter,
   catalog_filter:      Option<CatalogGroup>,
   catalog_filter_open: bool,
   #[cfg(any(windows, target_os = "linux"))]
   manifest_open:       bool,
   #[cfg(windows)]
   frames_open:         Option<general::Frames>,
}

const RELEASE: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq, Eq)]
enum CatalogGroup {
   Desktop,
   Partial,
   Other,
}

impl Default for UiState {
   fn default() -> Self {
      Self {
         tab:                 Tab::General,
         filter:              PluginFilter::All,
         catalog_filter:      None,
         catalog_filter_open: false,
         #[cfg(any(windows, target_os = "linux"))]
         manifest_open:       false,
         #[cfg(windows)]
         frames_open:         None,
      }
   }
}

static UI_STATE: LazyLock<Mutex<UiState>> = LazyLock::new(|| Mutex::new(UiState::default()));

fn set_all_plugins(on: bool) {
   for plugin in phoenix_runtime::plugins() {
      if plugin.state.supported() && plugin.state.is_on() != on {
         phoenix_runtime::set_enabled(&plugin.name, on);
      }
   }
   crate::modal::force_redraw();
}

#[derive(Clone)]
enum Action {
   SetTab(Tab),
   SetFilter(PluginFilter),
   SetCatalogFilter(Option<CatalogGroup>),
   ToggleCatalogFilterMenu,
   OpenPlugin(String),
   ToggleStaff,
   ToggleDeveloperMode,
   SetStartupSetting(fn(&mut crate::config::LauncherConfig, bool)),
   #[cfg(windows)]
   SetFrames(general::Frames, u16),
   #[cfg(windows)]
   ToggleFramesMenu(general::Frames),
   SetPrerelease,
   ChannelStep(ChannelStep),
   ReloadAll,
   ShowMore,
   SetAllPlugins(bool),
   OpenDevTools,
   JoinServer,
   CheckUpdates,
   ApplyUpdates,
   RestartVelacord,
   RestartWithoutPlugins,
   UninstallVelacord,
   #[cfg(any(windows, target_os = "linux"))]
   DiscordUpdate(DiscordStep),
   RefreshCatalog,
   TogglePlugin(String),
   EditPluginCode(String),
   OpenInstallUrl,
   InstallFromFile,
   UninstallPlugin(String),
   InstallCatalog(String),
   InstallFromRepo(String, String),
   AddRepository,
   RemoveRepository(String),
   ToggleTheme(String),
   ImportThemeFile,
   ImportThemeUrl,
   DeleteTheme(String),
   ThemeSettings(String),
   OpenThemesFolder,
   OpenPluginsFolder,
   CopyText(String, String),
   RestartDiscord,
   Choose(Vec<Self>),
}

#[derive(Clone, Copy)]
enum ChannelStep {
   Download,
   Cancel,
}

#[cfg(any(windows, target_os = "linux"))]
#[derive(Clone, Copy)]
enum DiscordStep {
   Check,
   Download,
   Cancel,
   Restart,
   RefreshManifests,
   SelectManifest(usize),
   ToggleManifestMenu,
   InstallSelected,
   CustomManifest,
}

static ACTIONS: LazyLock<Mutex<Vec<Action>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn register_action(action: Action) -> u64 {
   let mut list = ACTIONS.lock().unwrap_or_else(PoisonError::into_inner);
   let id = list.len() as u64;
   list.push(action);
   id
}

fn lookup_action(id: u64) -> Option<Action> {
   let list = ACTIONS.lock().unwrap_or_else(PoisonError::into_inner);
   usize::try_from(id)
      .ok()
      .and_then(|idx| list.get(idx).cloned())
}

unsafe fn switch_callback(
   self_ptr: *const u64,
   checked: u8,
   _window: *mut c_void,
   _app: *mut c_void,
) {
   if self_ptr.is_null() {
      return;
   }
   let _ = std::panic::catch_unwind(|| {
      let id = unsafe { *self_ptr };
      let on = checked != 0;
      let Some(action) = lookup_action(id) else {
         return;
      };
      match action {
         Action::ToggleStaff => phoenix_runtime::set_staff_enabled(on),
         Action::ToggleDeveloperMode => {
            if on {
               general::confirm_developer_mode();
            } else {
               crate::config::update(|config| config.developer_mode = false);
               std::thread::spawn(crate::config::save_or_report);
               log::info!("velacord developer mode disabled");
            }
            crate::settings::refresh();
         },
         Action::SetStartupSetting(set) => {
            crate::config::update(|config| set(config, on));
            std::thread::spawn(crate::config::save_or_report);
            crate::settings::refresh();
         },
         Action::SetPrerelease => {
            crate::channel_gate::request(if on {
               phoenix_runtime::update::Channel::Prerelease
            } else {
               phoenix_runtime::update::Channel::Stable
            });
            crate::settings::refresh();
         },
         Action::TogglePlugin(name) => phoenix_runtime::set_enabled(&name, on),
         Action::ToggleTheme(file) => themes::toggle(file, on),
         _ => {},
      }
   });
}

unsafe fn select_callback(
   self_ptr: *const u64,
   value: *const SharedString,
   window: *mut c_void,
   app: *mut c_void,
) {
   if self_ptr.is_null() || value.is_null() {
      return;
   }
   let _ = std::panic::catch_unwind(|| {
      let (id, value) = unsafe { (*self_ptr, shared_str(value)) };
      let Some(Action::Choose(options)) = lookup_action(id) else {
         return;
      };
      if let Some(pick) = value.and_then(|at| options.get(at.parse::<usize>().ok()?).cloned()) {
         run(pick, window, app);
      }
   });
}

unsafe extern "C" fn button_callback(
   self_ptr: *const u64,
   _event: *const c_void,
   window: *mut c_void,
   app: *mut c_void,
) {
   if self_ptr.is_null() {
      return;
   }
   let _ = std::panic::catch_unwind(|| {
      let id = unsafe { *self_ptr };
      if let Some(action) = lookup_action(id) {
         run(action, window, app);
      }
   });
}

#[expect(clippy::too_many_lines, reason = "one arm per action")]
fn run(action: Action, window: *mut c_void, app: *mut c_void) {
   let _ = std::panic::catch_unwind(move || {
      match action {
         Action::SetTab(tab) => {
            select_tab(tab);
         },
         Action::SetFilter(filter) => {
            let mut ui = UI_STATE.lock().unwrap_or_else(PoisonError::into_inner);
            ui.filter = filter;
         },
         Action::SetCatalogFilter(group) => {
            let mut ui = UI_STATE.lock().unwrap_or_else(PoisonError::into_inner);
            ui.catalog_filter = group;
            ui.catalog_filter_open = false;
         },
         Action::ToggleCatalogFilterMenu => {
            let mut ui = UI_STATE.lock().unwrap_or_else(PoisonError::into_inner);
            ui.catalog_filter_open = !ui.catalog_filter_open;
         },
         #[cfg(windows)]
         Action::SetFrames(which, frames) => general::set_frames(which, frames),
         #[cfg(windows)]
         Action::ToggleFramesMenu(which) => {
            let mut ui = UI_STATE.lock().unwrap_or_else(PoisonError::into_inner);
            ui.frames_open = (ui.frames_open != Some(which)).then_some(which);
         },
         Action::OpenPlugin(name) => plugin_page::open(&name, window, app),
         Action::ReloadAll => phoenix_runtime::reload_all(),
         Action::ShowMore => plugins::show_more(),
         Action::SetAllPlugins(on) => set_all_plugins(on),
         Action::OpenDevTools => phoenix_ui_desktop::open_devtools(),
         Action::JoinServer => {
            if let Err(err) = phoenix_ui_desktop::open_url(general::SERVER_INVITE) {
               log::warn!("velacord: open invite: {err}");
            }
         },
         Action::ChannelStep(ChannelStep::Download) => crate::channel_gate::download(),
         Action::ChannelStep(ChannelStep::Cancel) => crate::channel_gate::cancel(),
         Action::CheckUpdates => update::check_now(),
         Action::ApplyUpdates => update::apply(),
         Action::RestartVelacord => {
            crate::safe_mode::leave();
            crate::restart_after_update();
         },
         Action::RestartWithoutPlugins => {
            std::thread::spawn(crate::safe_mode::restart_without_plugins);
         },
         Action::UninstallVelacord => {
            std::thread::spawn(crate::removal::ask);
         },
         #[cfg(any(windows, target_os = "linux"))]
         Action::DiscordUpdate(step) => general::run_discord_step(step),
         Action::RefreshCatalog => {
            update::refresh_catalog();
            phoenix_runtime::repos::fetch_all(true);
         },
         Action::AddRepository => open_add_repository(),
         Action::RemoveRepository(url) => {
            if let Err(err) = phoenix_runtime::repos::remove(&url) {
               log::warn!("velacord settings: remove repository {url}: {err}");
               phoenix_ui_desktop::toast("Couldn't remove that repository. Try again.");
            }
         },
         Action::EditPluginCode(name) => {
            let Some(source) = phoenix_runtime::source(&name) else {
               phoenix_ui_desktop::toast("Couldn't open the code of this plugin");
               return;
            };
            crate::modal::open_code_editor(name, source);
         },
         Action::OpenInstallUrl => {
            crate::modal::open_install_url();
         },
         Action::InstallFromFile => {
            std::thread::spawn(|| {
               let Some((file_name, bytes)) = phoenix_ui_desktop::pick_plugin_file() else {
                  return;
               };
               match phoenix_runtime::install_file(&file_name, bytes) {
                  Ok(installed) => {
                     log::info!("velacord settings: {installed} from {file_name}");
                     phoenix_ui_desktop::toast(&installed.to_string());
                     crate::settings::refresh();
                  },
                  Err(phoenix_runtime::Error::Declined { .. }) => {},
                  Err(err) => {
                     log::warn!("velacord settings: install file {file_name}: {err}");
                     phoenix_ui_desktop::toast(&words::with_reason(
                        "Couldn't install the plugin",
                        &err.to_string(),
                        "Check the file or link and try again.",
                     ));
                  },
               }
            });
         },
         Action::UninstallPlugin(name) => {
            if let Err(err) = phoenix_runtime::uninstall(&name) {
               log::warn!("velacord settings: uninstall {name}: {err}");
            }
         },
         Action::ImportThemeFile => themes::import_file(),
         Action::ImportThemeUrl => themes::import_url(),
         Action::DeleteTheme(file) => themes::delete(file),
         Action::ThemeSettings(file) => themes::open_settings(file),
         Action::OpenThemesFolder => themes::open_folder(),
         Action::OpenPluginsFolder => plugins::open_folder(),
         Action::CopyText(text, done) => {
            match phoenix_ui_desktop::copy(&text) {
               Ok(()) => phoenix_ui_desktop::toast(&done),
               Err(err) => {
                  log::warn!("velacord settings: copy: {err}");
                  phoenix_ui_desktop::toast("Couldn't copy that. Try again.");
               },
            }
         },
         Action::RestartDiscord => {
            std::thread::spawn(|| {
               if let Some(platform) = phoenix_runtime::platform()
                  && let Err(err) = platform.restart()
               {
                  log::warn!("velacord settings: restart: {err:?}");
                  phoenix_ui_desktop::toast("Couldn't restart Discord. Close it and open it again.");
               }
            });
         },
         Action::InstallCatalog(name) => {
            std::thread::spawn(move || announce_install(&name, update::install_listed(&name)));
         },
         Action::InstallFromRepo(repo, name) => {
            std::thread::spawn(move || install_from_repo(&repo, &name));
         },
         _ => {},
      }
   });
}

fn open_add_repository() {
   crate::modal::open_prompt(crate::modal::Prompt {
      title:     "Plugin repository: an https:// index URL or a GitHub owner/repo".to_owned(),
      on_submit: Arc::new(|text| {
         match phoenix_runtime::repos::add(&text) {
            Ok(url) => {
               let label = phoenix_runtime::repos::label(&url);
               phoenix_ui_desktop::toast(&format!("Added repository {label}"));
            },
            Err(err) => {
               log::warn!("velacord settings: add repository: {err}");
               phoenix_ui_desktop::toast(
                  "Couldn't add that repository. Check the link and try again.",
               );
            },
         }
      }),
   });
}

fn install_from_repo(repo: &str, name: &str) {
   let Some(item) = phoenix_runtime::repos::find(repo, name) else {
      phoenix_ui_desktop::toast(&format!("{name} is no longer in that repository"));
      return;
   };
   announce_install(name, update::install_item(&item));
}

fn announce_install(
   name: &str,
   result: Result<phoenix_runtime::installer::Installed, phoenix_runtime::Error>,
) {
   match result {
      Ok(installed) => {
         log::info!("velacord settings: {installed}");
         phoenix_ui_desktop::toast(&installed.to_string());
         crate::settings::refresh();
      },
      Err(phoenix_runtime::Error::Declined { .. }) => {},
      Err(err) => {
         log::warn!("velacord settings: install {name}: {err}");
         phoenix_ui_desktop::toast(&words::with_reason(
                        "Couldn't install the plugin",
                        &err.to_string(),
                        "Check the file or link and try again.",
                     ));
      },
   }
}

pub fn located() -> bool {
   SYMBOLS.get().is_some()
}

pub fn locate(ix: &crate::located::LazyIndex<'_>) -> bool {
   if SYMBOLS.get().is_some() {
      return true;
   }

   let found = crate::located::GPUI.get(ix).and_then(|gpui| {
      let layout = crate::located::GPUI_LAYOUTS.get(ix)?;
      let callable = Gpui {
         div_new: sret_wrap(gpui.div_new)?,
         div_flex: sret_wrap(gpui.div_flex)?,
         div_flex_col: sret_wrap(gpui.div_flex_col)?,
         div_child_div: sret_wrap(gpui.div_child_div)?,
         div_child_button: sret_wrap(gpui.div_child_button)?,
         div_into_any: sret_wrap(gpui.div_into_any)?,
         str_into_any: gpui.str_into_any.map(sret_wrap).transpose()?,
         text_block: sret_wrap(gpui.text_block)?,
         switch_new: sret_wrap(gpui.switch_new)?,
         switch_into_div: sret_wrap(gpui.switch_into_div)?,
         button_new: sret_wrap(gpui.button_new)?,
         action_row: sret_wrap(gpui.action_row)?,
         ..gpui
      };
      Ok((callable, layout, gpui.div_into_any))
   });
   #[cfg(x86_desktop)]
   let hover_style = found.as_ref().ok().and_then(|(gpui, layout, _)| {
      match crate::located::get("gpui::hover_style", || locate::gpui::hover_style(ix, gpui, layout)) {
         Ok(hover) => {
            let init = hover
               .default
               .map(|init| unsafe { std::mem::transmute::<usize, StyleDefaultFn>(init) });
            Some((hover.slot, init))
         },
         Err(err) => {
            log::warn!("desktop gpui: {err}, leaving hover styling off");
            None
         },
      }
   });
   let (
      Gpui {
         caller_loc,
         div_new,
         div_flex,
         div_flex_col,
         div_style_mut,
         div_child_div,
         div_child_button,
         div_into_any,
         div_push_any,
         str_into_any,
         text_block,
         switch_new,
         switch_into_div,
         button_new,
         action_row,
         alloc_or_oom,
         ..
      },
      found_layout,
      div_into_any_raw,
   ) = match found {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop gpui: {err}, leaving the settings page and accessories off");
         return false;
      },
   };

   let symbols = unsafe {
      GpuiSymbols {
         caller_loc:       caller_loc as *const c_void,
         div_new:          std::mem::transmute::<usize, DivNewFn>(div_new),
         div_flex:         std::mem::transmute::<usize, DivMutFn>(div_flex),
         div_flex_col:     std::mem::transmute::<usize, DivMutFn>(div_flex_col),
         div_style_mut:    std::mem::transmute::<usize, DivStyleMutFn>(div_style_mut),
         div_child_div:    std::mem::transmute::<usize, DivChildDivFn>(div_child_div),
         div_child_button: std::mem::transmute::<usize, DivChildBtnFn>(div_child_button),
         div_into_any:     std::mem::transmute::<usize, DivIntoAnyFn>(div_into_any),
         div_into_any_raw,
         div_push_any:     div_push_any
            .map(|addr| std::mem::transmute::<usize, DivPushAnyFn>(addr)),
         str_into_any:     str_into_any
            .map(|addr| std::mem::transmute::<usize, StrIntoAnyFn>(addr)),
         text_block:       std::mem::transmute::<usize, TextBlockFn>(text_block),
         switch_new:       std::mem::transmute::<usize, SwitchNewFn>(switch_new),
         switch_into_div:  std::mem::transmute::<usize, SwitchIntoDivFn>(switch_into_div),
         button_new:       std::mem::transmute::<usize, ButtonNewFn>(button_new),
         action_row:       std::mem::transmute::<usize, ActionRowFn>(action_row),
         alloc_or_oom:     std::mem::transmute::<usize, AllocOrOomFn>(alloc_or_oom),
         #[cfg(x86_desktop)]
         hover_style,
         layout:           found_layout,
      }
   };
   let _ = SYMBOLS.set(symbols);
   log::info!(
      "desktop gpui: resolved native Mana builders (div={div_new:#x}, style={div_style_mut:#x}, \
       switch={switch_new:#x}, button={button_new:#x}, row={action_row:#x}, \
       push_any={div_push_any:#x?}, str_any={str_into_any:#x?})"
   );
   log::info!("desktop gpui: {found_layout:x?}");
   true
}

fn chain(f: DivMutFn, mut div: RawDiv) -> RawDiv {
   let mut out = RawDiv::zeroed();
   unsafe { f(&raw mut out, &raw mut div) };
   out
}

pub fn host_alloc(size: usize, align: usize) -> Option<*mut u8> {
   SYMBOLS.get().map(|sym| unsafe { (sym.alloc_or_oom)(align, size) })
}

pub fn layout() -> Option<&'static GpuiLayout> {
   SYMBOLS.get().map(|sym| &sym.layout)
}

pub fn caller_loc() -> Option<*const c_void> {
   SYMBOLS.get().map(|sym| sym.caller_loc)
}

pub fn alloc_or_oom_addr() -> Option<usize> {
   SYMBOLS.get().map(|sym| sym.alloc_or_oom as usize)
}

pub struct Style {
   ptr:    *mut u8,
   pub at: &'static StyleOffsets,
}

impl Style {
   pub fn over(ptr: *mut u8) -> Option<Self> {
      Some(Self {
         ptr,
         at: &layout()?.style,
      })
   }

   pub const fn start(&self) -> *mut u8 {
      self.ptr
   }

   pub fn read(&self, field: usize) -> u8 {
      if field < self.at.bytes {
         unsafe { self.ptr.add(field).read() }
      } else {
         0
      }
   }

   pub fn read_length(&self, field: usize) -> u64 {
      if field + 8 <= self.at.bytes {
         unsafe { self.ptr.add(field).cast::<u64>().read_unaligned() }
      } else {
         0
      }
   }

   fn put<T>(&self, field: usize, value: T) {
      if field + size_of::<T>() <= self.at.bytes {
         unsafe { self.ptr.add(field).cast::<T>().write_unaligned(value) };
      }
   }

   pub fn set(&self, field: usize, value: u8) {
      self.put(field, value);
   }

   pub fn length(&self, field: usize, value: u64) {
      self.put(field, value);
   }

   pub fn lengths(&self, fields: &[usize], value: u64) {
      for &field in fields {
         self.length(field, value);
      }
   }

   pub fn pad_xy(&self, x: f32, y: f32) {
      self.lengths(&[self.at.padding[1], self.at.padding[3]], gpui_px(x));
      self.lengths(&[self.at.padding[0], self.at.padding[2]], gpui_px(y));
   }

   pub fn hsla(&self, field: usize, hsla: [f32; 4]) {
      if field + 20 <= self.at.bytes {
         self.put(field, 1u32);
         self.put(field + 4, hsla);
      }
   }

   pub fn float(&self, field: usize, value: f32) {
      if field + 8 <= self.at.bytes {
         self.put(field, 1u32);
         self.put(field + 4, value);
      }
   }

   pub fn text_line(&self, line: TextLine, thickness: f32) {
      self.put(line.at + line.color, [0u32; 5]);
      self.put(line.at + line.thickness, thickness);
      if let Some(wavy) = line.wavy {
         self.put(line.at + wavy, 0u8);
      }
   }

   pub fn shared_string(&self, field: usize, value: SharedString) {
      self.put(field, value);
   }

   pub fn read_solid_background(&self) -> Option<[f32; 4]> {
      let field = self.at.background;
      if field + 0x48 > self.at.bytes || self.read_length(field) != 0 {
         return None;
      }
      Some(unsafe { self.ptr.add(field + 8).cast::<[f32; 4]>().read_unaligned() })
   }

   pub fn solid_background(&self, hsla: [f32; 4]) {
      let field = self.at.background;
      if field + 0x48 <= self.at.bytes {
         self.put(field, 0u64);
         self.put(field + 8, hsla);
         self.put(field + 0x18, [0u64; 6]);
      }
   }
}

struct Builder {
   sym:   &'static GpuiSymbols,
   theme: chrome::Theme,
   size:  fn(f32) -> u64,
}

impl Builder {
   fn new(sym: &'static GpuiSymbols) -> Self {
      Self {
         sym,
         theme: chrome::Theme::live(),
         size: gpui_px,
      }
   }

   fn zoomed(self) -> Self {
      Self {
         size: zoomed,
         ..self
      }
   }

   fn raw_div(&self) -> RawDiv {
      let mut d = RawDiv::zeroed();
      unsafe { (self.sym.div_new)(&raw mut d, self.sym.caller_loc) };
      d
   }

   fn style_div(&self, div: &mut RawDiv, f: impl FnOnce(&Style)) {
      let ptr = unsafe { (self.sym.div_style_mut)(&raw mut *div) };
      if !ptr.is_null() {
         f(&Style {
            ptr,
            at: &self.sym.layout.style,
         });
      }
   }

   fn v_stack(&self, gap_px: f32) -> RawDiv {
      let d = chain(self.sym.div_flex, self.raw_div());
      let mut d = chain(self.sym.div_flex_col, d);
      self.style_div(&mut d, |s| s.lengths(&s.at.gap, gpui_px(gap_px)));
      d
   }

   fn h_row(&self, gap_px: f32, space_between: bool) -> RawDiv {
      self.h_row_gap(gpui_px(gap_px), space_between)
   }

   fn h_row_gap(&self, gap: u64, space_between: bool) -> RawDiv {
      const ALIGN_CENTER: u8 = 4;
      const JUSTIFY_SPACE_BETWEEN: u8 = 6;
      let mut d = chain(self.sym.div_flex, self.raw_div());
      self.style_div(&mut d, |s| {
         s.lengths(&s.at.gap, gap);
         s.set(s.at.align_items, ALIGN_CENTER);
         if space_between {
            s.set(s.at.justify_content, JUSTIFY_SPACE_BETWEEN);
         }
      });
      d
   }

   fn card(&self, gap_px: f32, pad_px: f32, radius_px: f32, border_alpha: f32) -> RawDiv {
      let border = chrome::Theme::alpha(self.theme.border, border_alpha);
      let mut d = self.v_stack(gap_px);
      self.style_div(&mut d, |s| {
         s.lengths(&s.at.border_widths, gpui_px(1.0));
         s.lengths(&s.at.corner_radii, gpui_px(radius_px));
         s.lengths(&s.at.padding, gpui_px(pad_px));
         s.hsla(s.at.border_color, border);
      });
      d
   }

   fn compat_badge(&self, compat: DesktopCompat) -> Option<RawDiv> {
      let label = compat.tag()?;
      let (bg, text) = compat.colors()?;
      let mut badge = self.text_line(label, text, 12.0)?;
      self.style_div(&mut badge, |s| {
         s.solid_background(bg);
         s.lengths(&s.at.corner_radii, gpui_px(6.0));
         s.pad_xy(10.0, 4.0);
      });
      Some(badge)
   }

   fn wrap_row(&self, gap_px: f32) -> RawDiv {
      const FLEX_WRAP: u8 = 1;
      let mut row = self.h_row(gap_px, false);
      self.style_div(&mut row, |s| {
         s.set(s.at.flex_wrap, FLEX_WRAP);
         s.lengths(&s.at.gap, gpui_px(gap_px));
      });
      row
   }

   #[expect(clippy::too_many_arguments, reason = "a button plus its tooltip")]
   fn push_tip_button(
      &self,
      parent: RawDiv,
      id: &str,
      label: &str,
      tip: &str,
      variant: BtnVariant,
      size: BtnSize,
      action: Action,
   ) -> RawDiv {
      #[cfg(any(x86_desktop, target_os = "macos"))]
      {
         let mut parent = parent;
         let cell = self.push_button(
            chain(self.sym.div_flex, self.raw_div()),
            id,
            label,
            variant,
            size,
            action.clone(),
         );
         if let Some(mut tipped) =
            crate::composer::buttons::with_tooltip(cell, &format!("{id}-tip"), tip)
            && self.push_any(&mut parent, &mut tipped)
         {
            return parent;
         }
         let _ = tip;
         return self.push_button(parent, id, label, variant, size, action);
      }
      #[cfg(not(any(x86_desktop, target_os = "macos")))]
      {
         let _ = tip;
         self.push_button(parent, id, label, variant, size, action)
      }
   }

   fn chip(&self, label: &str, tint: [f32; 4], alpha: f32) -> Option<RawDiv> {
      let mut pill = self.text_line(label, tint, 12.0)?;
      self.style_div(&mut pill, |s| {
         s.solid_background([tint[0], tint[1], tint[2], alpha]);
         s.lengths(&s.at.corner_radii, gpui_px(6.0));
         s.pad_xy(9.0, 3.0);
      });
      Some(pill)
   }

   #[cfg(any(windows, target_os = "linux"))]
   fn progress_bar(&self, done: f32) -> RawDiv {
      const BAR_PX: f32 = 6.0;
      let pal = crate::mana_theme::velacord_palette();
      let track = crate::mana_theme::color_to_hsla(pal.border, Some(0.35));
      let fill = crate::mana_theme::color_to_hsla(pal.accent, None);
      let mut bar = self.raw_div();
      self.style_div(&mut bar, |s| {
         s.length(s.at.size[0], W_FULL);
         s.length(s.at.size[1], gpui_px(BAR_PX));
         s.lengths(&s.at.corner_radii, gpui_px(BAR_PX / 2.0));
         s.solid_background(track);
      });
      let mut filled = self.raw_div();
      self.style_div(&mut filled, |s| {
         s.length(s.at.size[0], fraction(done.clamp(0.0, 1.0)));
         s.length(s.at.size[1], gpui_px(BAR_PX));
         s.lengths(&s.at.corner_radii, gpui_px(BAR_PX / 2.0));
         s.solid_background(fill);
      });
      self.push_div(bar, filled)
   }

   fn divider(&self) -> RawDiv {
      let border = chrome::Theme::alpha(self.theme.border, 0.24);
      let mut d = self.raw_div();
      self.style_div(&mut d, |s| {
         s.length(s.at.border_widths[2], gpui_px(1.0));
         s.length(s.at.size[1], gpui_px(1.0));
         s.hsla(s.at.border_color, border);
      });
      d
   }

   fn push_div(&self, mut parent: RawDiv, mut child: RawDiv) -> RawDiv {
      let mut out = RawDiv::zeroed();
      unsafe { (self.sym.div_child_div)(&raw mut out, &raw mut parent, &raw mut child) };
      out
   }

   fn build_button(
      &self,
      id: &str,
      label: &str,
      variant: BtnVariant,
      size: BtnSize,
      action: Action,
   ) -> RawButton {
      let rc_ptr = rc_u64(self.sym, register_action(action));
      new_button(
         self.sym,
         id,
         label,
         variant,
         size,
         &raw const BUTTON_FN_VTBL,
         rc_ptr,
      )
   }

   fn push_button(
      &self,
      mut parent: RawDiv,
      id: &str,
      label: &str,
      variant: BtnVariant,
      size: BtnSize,
      action: Action,
   ) -> RawDiv {
      let mut btn = self.build_button(id, label, variant, size, action);
      let mut out = RawDiv::zeroed();
      unsafe { (self.sym.div_child_button)(&raw mut out, &raw mut parent, &raw mut btn) };
      out
   }

   fn text_block(&self, title: &str, subtitle: &str) -> RawDiv {
      let title = SharedString::from_str(title);
      let subtitle = SharedString::from_str(subtitle);
      let mut out = RawDiv::zeroed();
      unsafe { (self.sym.text_block)(&raw mut out, &raw const title, &raw const subtitle) };
      out
   }

   fn switch_row(
      &self,
      id: &str,
      label: &str,
      description: Option<&str>,
      checked: bool,
      action: Action,
   ) -> RawDiv {
      let rc_ptr = rc_u64(self.sym, register_action(action));
      new_switch(
         self.sym,
         id,
         label,
         description,
         checked,
         &raw const SWITCH_FN_VTBL,
         rc_ptr,
      )
   }

   #[expect(clippy::too_many_arguments, reason = "one per GPUI row part")]
   fn action_row(
      &self,
      id: &str,
      title: &str,
      subtitle: &str,
      button_label: &str,
      variant: BtnVariant,
      size: BtnSize,
      action: Action,
   ) -> RawDiv {
      let title_ss = SharedString::from_str(title);
      let sub_ss = SharedString::from_str(subtitle);
      let mut btn = self.build_button(id, button_label, variant, size, action);
      let mut out = RawDiv::zeroed();
      unsafe {
         (self.sym.action_row)(
            &raw mut out,
            &raw const title_ss,
            &raw const sub_ss,
            &raw mut btn,
         );
      }
      out
   }

   fn write_any(&self, mut div: RawDiv, sret: *mut RawAnyElement) {
      unsafe {
         (self.sym.div_into_any)(sret, &raw mut div);
      }
   }

   fn push_any(&self, parent: &mut RawDiv, child: &mut RawAnyElement) -> bool {
      let Some(push) = self.sym.div_push_any else {
         return false;
      };
      unsafe {
         let children = parent
            .as_mut_ptr()
            .add(self.sym.layout.div.children)
            .cast::<c_void>();
         push(children, child);
      }
      true
   }

   fn clickable(&self, mut div: RawDiv, action: Action) -> RawDiv {
      let id = register_action(action);
      self.style_div(&mut div, |s| s.set(s.at.mouse_cursor, CURSOR_POINTING_HAND));
      crate::modal::listen_mouse_down(&mut div, (id + 1) as *mut u8, &PRESS_VTBL);
      div
   }

   fn dropdown(
      &self,
      chosen: &str,
      open: bool,
      options: &[(&str, bool)],
      checks: bool,
      clickable: impl Fn(RawDiv, Option<usize>) -> RawDiv,
   ) -> (RawDiv, Option<RawDiv>) {
      let pal = self.theme;
      let text = pal.text;
      let muted = pal.muted;
      let mut picker = self.h_row(8.0, true);
      self.input_surface(&mut picker);
      self.style_div(&mut picker, |s| s.length(s.at.size[0], fraction(0.5)));
      if let Some(label) = self.text_line(chosen, text, 15.0) {
         picker = self.push_div(picker, label);
      }
      let chevron = if open { "\u{25b4}" } else { "\u{25be}" };
      if let Some(chevron) = self.text_line(chevron, muted, 14.0) {
         picker = self.push_div(picker, chevron);
      }
      let picker = clickable(picker, None);
      if !open {
         return (picker, None);
      }
      let mut menu = self.v_stack(2.0);
      self.input_surface(&mut menu);
      self.style_div(&mut menu, |s| {
         s.lengths(&s.at.padding, gpui_px(4.0));
         s.length(s.at.size[0], fraction(0.5));
      });
      let chosen_bg = chrome::Theme::alpha(pal.accent, 0.18);
      let accent = pal.accent;
      for (at, &(label, chosen)) in options.iter().enumerate() {
         let Some(line) = self.text_line(label, if chosen { text } else { muted }, 14.0) else {
            continue;
         };
         let mut option = if checks {
            let mut row = self.push_div(self.h_row(8.0, true), line);
            if chosen && let Some(check) = self.text_line("\u{2713}", accent, 14.0) {
               row = self.push_div(row, check);
            }
            row
         } else {
            line
         };
         self.style_div(&mut option, |s| {
            s.pad_xy(10.0, 8.0);
            s.lengths(&s.at.corner_radii, gpui_px(6.0));
            if chosen {
               s.solid_background(chosen_bg);
            }
         });
         menu = self.push_div(menu, clickable(option, Some(at)));
      }
      (picker, Some(menu))
   }

   fn input_surface(&self, div: &mut RawDiv) {
      let theme = self.theme;
      self.style_div(div, |s| {
         s.lengths(&s.at.border_widths, gpui_px(1.0));
         s.lengths(&s.at.corner_radii, gpui_px(8.0));
         s.pad_xy(12.0, 10.0);
         s.hsla(s.at.border_color, chrome::Theme::alpha(theme.border, 0.6));
         s.solid_background(theme.code);
      });
   }

   fn icon_button(&self, svg: &str, fallback: &str, action: Action) -> Option<RawDiv> {
      let color = self.theme.muted;
      let mut button = chain(self.sym.div_flex, self.raw_div());
      self.style_div(&mut button, |s| {
         s.lengths(&s.at.padding, gpui_px(4.0));
         s.lengths(&s.at.corner_radii, gpui_px(4.0));
      });
      if let (Some(svgs), Some(path)) = (SVG.get(), crate::icons::register(svg)) {
         let mut icon = svg_icon(self, svgs, path, gpui_px(18.0), color);
         self.push_any(&mut button, &mut icon);
      } else {
         button = self.push_div(button, self.text_line(fallback, color, 16.0)?);
      }
      Some(self.clickable(button, action))
   }

   fn text_line(&self, text: &str, color_hsla: [f32; 4], font_px: f32) -> Option<RawDiv> {
      self.text_line_weighted(text, color_hsla, font_px, None)
   }

   fn text_line_weighted(
      &self,
      text: &str,
      color_hsla: [f32; 4],
      font_px: f32,
      weight: Option<f32>,
   ) -> Option<RawDiv> {
      self.text_line_sized(
         text,
         color_hsla,
         (self.size)(font_px),
         (self.size)(font_px + 4.0),
         weight,
      )
   }

   fn text_line_sized(
      &self,
      text: &str,
      color_hsla: [f32; 4],
      font_size: u64,
      line_height: u64,
      weight: Option<f32>,
   ) -> Option<RawDiv> {
      let str_into_any = self.sym.str_into_any?;
      let mut line_div = self.raw_div();
      self.style_div(&mut line_div, |s| {
         s.length(s.at.font_size, font_size);
         s.length(s.at.line_height, line_height);
         s.hsla(s.at.text_color, color_hsla);
         if let (Some(field), Some(weight)) = (s.at.font_weight, weight) {
            s.float(field, weight);
         }
      });
      let mut ss = SharedString::from_str(text);
      let mut any = unsafe {
         let mut out = MaybeUninit::<RawAnyElement>::uninit();
         str_into_any(out.as_mut_ptr(), &raw mut ss);
         out.assume_init()
      };
      if !self.push_any(&mut line_div, &mut any) {
         return None;
      }
      Some(line_div)
   }
}

pub fn div_into_any_addr() -> Option<usize> {
   SYMBOLS.get().map(|s| s.div_into_any_raw)
}

pub fn raw_div() -> Option<RawDiv> {
   let sym = SYMBOLS.get()?;
   Some(Builder::new(sym).raw_div())
}

pub fn style_div(div: &mut RawDiv, f: impl FnOnce(&Style)) {
   if let Some(sym) = SYMBOLS.get() {
      Builder::new(sym).style_div(div, f);
   }
}

#[cfg(x86_desktop)]
pub fn hover_background(div: &mut RawDiv, id: &str, color: [f32; 4]) {
   hover_style(div, id, |s| s.solid_background(color));
}

#[cfg(not(x86_desktop))]
pub const fn hover_background(_div: &mut RawDiv, _id: &str, _color: [f32; 4]) {}

#[cfg(not(x86_desktop))]
pub const fn supports_hover_style() -> bool {
   false
}

#[cfg(x86_desktop)]
fn unset_refinement() -> Option<&'static [u8]> {
   static UNSET: OnceLock<Option<Box<[u8]>>> = OnceLock::new();
   UNSET
      .get_or_init(|| {
         let sym = SYMBOLS.get()?;
         let mut div = Builder::new(sym).raw_div();
         unsafe {
            let ptr = (sym.div_style_mut)(&raw mut div);
            (!ptr.is_null())
               .then(|| std::slice::from_raw_parts(ptr, sym.layout.style.bytes).into())
         }
      })
      .as_deref()
}

#[cfg(x86_desktop)]
pub fn supports_hover_style() -> bool {
   SYMBOLS
      .get()
      .and_then(|sym| sym.hover_style)
      .is_some_and(|(_, init)| init.is_some() || unset_refinement().is_some())
      && crate::modal::supports_div_id()
}

#[cfg(x86_desktop)]
#[expect(clippy::cast_ptr_alignment, reason = "the slot uses unaligned reads and writes")]
pub fn hover_style(div: &mut RawDiv, id: &str, f: impl FnOnce(&Style)) -> bool {
   let Some(sym) = SYMBOLS.get() else { return false };
   let Some((slot, init)) = sym.hover_style else { return false };
   let unset = if init.is_some() { None } else { unset_refinement() };
   if init.is_none() && unset.is_none() || !crate::modal::set_div_id(div, id) {
      return false;
   }
   unsafe {
      let inter = div
         .as_mut_ptr()
         .add(sym.layout.div.interactivity)
         .cast::<*mut u8>()
         .read_unaligned();
      if inter.is_null() {
         return false;
      }
      let slot = inter.add(slot).cast::<*mut u8>();
      if !slot.read_unaligned().is_null() {
         return false;
      }
      let hover = (sym.alloc_or_oom)(8, sym.layout.style.bytes);
      if let Some(init) = init {
         init(hover);
      } else if let Some(unset) = unset {
         std::ptr::copy_nonoverlapping(unset.as_ptr(), hover, unset.len());
      }
      f(&Style { ptr: hover, at: &sym.layout.style });
      slot.write_unaligned(hover);
   }
   true
}

pub fn v_stack(gap_px: f32) -> Option<RawDiv> {
   let sym = SYMBOLS.get()?;
   Some(Builder::new(sym).v_stack(gap_px))
}

pub fn h_row(gap_px: f32, space_between: bool) -> Option<RawDiv> {
   let sym = SYMBOLS.get()?;
   Some(Builder::new(sym).h_row(gap_px, space_between))
}

pub fn dropdown(
   chosen: &str,
   open: bool,
   options: &[(&str, bool)],
   checks: bool,
   clickable: impl Fn(RawDiv, Option<usize>) -> RawDiv,
) -> Option<(RawDiv, Option<RawDiv>)> {
   let sym = SYMBOLS.get()?;
   Some(Builder::new(sym).dropdown(chosen, open, options, checks, clickable))
}

pub fn pointing(div: &mut RawDiv) {
   style_div(div, |s| s.set(s.at.mouse_cursor, CURSOR_POINTING_HAND));
}

pub fn push_div(parent: RawDiv, child: RawDiv) -> RawDiv {
   let Some(sym) = SYMBOLS.get() else {
      return parent;
   };
   Builder::new(sym).push_div(parent, child)
}

pub fn push_any(parent: &mut RawDiv, child: &mut RawAnyElement) -> bool {
   let Some(sym) = SYMBOLS.get() else {
      return false;
   };
   Builder::new(sym).push_any(parent, child)
}

pub fn str_to_any(text: &str) -> Option<RawAnyElement> {
   let str_into_any = SYMBOLS.get()?.str_into_any?;
   let mut ss = SharedString::from_str(text);
   unsafe {
      let mut out = MaybeUninit::<RawAnyElement>::uninit();
      str_into_any(out.as_mut_ptr(), &raw mut ss);
      Some(out.assume_init())
   }
}

pub fn build_raw_button(
   id: &str,
   label: &str,
   variant: BtnVariant,
   size: BtnSize,
   vtbl: *const RcFnVtbl,
   action_id: u64,
) -> Option<RawButton> {
   let sym = SYMBOLS.get()?;
   let rc_ptr = alloc_rc_u64(action_id)?;
   Some(new_button(sym, id, label, variant, size, vtbl, rc_ptr))
}

pub fn build_raw_switch(
   id: &str,
   label: &str,
   description: Option<&str>,
   checked: bool,
   vtbl: *const RcFnVtbl,
   action_id: u64,
) -> Option<RawDiv> {
   let sym = SYMBOLS.get()?;
   let rc_ptr = alloc_rc_u64(action_id)?;
   Some(new_switch(
      sym,
      id,
      label,
      description,
      checked,
      vtbl,
      rc_ptr,
   ))
}

fn new_switch(
   sym: &GpuiSymbols,
   id: &str,
   label: &str,
   description: Option<&str>,
   checked: bool,
   vtbl: *const RcFnVtbl,
   rc_ptr: *mut RcInner,
) -> RawDiv {
   let at = &sym.layout.switch;
   let id_static = intern(id);
   let mut sw = RawSwitch::zeroed();
   unsafe {
      (sym.switch_new)(
         &raw mut sw,
         id_static.as_ptr(),
         id_static.len(),
         u8::from(checked),
      );
   }
   sw.put(at.label, SharedString::from_str(label));
   if let Some(desc) = description
      && !desc.is_empty()
   {
      sw.put(at.description, SharedString::from_str(desc));
   }
   sw.put(at.on_change, rc_ptr);
   sw.put(at.on_change + 8, vtbl);

   let mut out = RawDiv::zeroed();
   unsafe { (sym.switch_into_div)(&raw mut out, &raw mut sw) };
   out
}

fn new_button(
   sym: &GpuiSymbols,
   id: &str,
   label: &str,
   variant: BtnVariant,
   size: BtnSize,
   vtbl: *const RcFnVtbl,
   rc_ptr: *mut RcInner,
) -> RawButton {
   let at = &sym.layout.button;
   let id_static = intern(id);
   let label_ss = SharedString::from_str(label);
   let mut btn = RawButton::zeroed();
   unsafe {
      (sym.button_new)(
         &raw mut btn,
         id_static.as_ptr(),
         id_static.len(),
         &raw const label_ss,
      );
   }
   btn.put(at.variant, variant as u8);
   btn.put(at.scale, size as u8);
   btn.put(at.on_click, rc_ptr);
   btn.put(at.on_click + 8, vtbl);
   btn
}

pub fn push_raw_button(mut parent: RawDiv, mut btn: RawButton) -> RawDiv {
   let Some(sym) = SYMBOLS.get() else {
      return parent;
   };
   let mut out = RawDiv::zeroed();
   unsafe { (sym.div_child_button)(&raw mut out, &raw mut parent, &raw mut btn) };
   out
}

pub fn flex(div: RawDiv) -> Option<RawDiv> {
   Some(chain(SYMBOLS.get()?.div_flex, div))
}

pub fn svg_any(path: &'static str, size: u64, color: [f32; 4]) -> Option<RawAnyElement> {
   let builder = Builder::new(SYMBOLS.get()?);
   Some(svg_icon(&builder, SVG.get()?, path, size, color))
}

pub fn text_block(title: &str, subtitle: &str) -> Option<RawDiv> {
   Some(Builder::new(SYMBOLS.get()?).text_block(title, subtitle))
}

pub fn write_any(div: RawDiv, sret: *mut RawAnyElement) {
   if let Some(sym) = SYMBOLS.get() {
      Builder::new(sym).write_any(div, sret);
   }
}

pub fn push_child(children: *mut c_void, element: &mut RawAnyElement) -> bool {
   let Some(push) = SYMBOLS.get().and_then(|sym| sym.div_push_any) else {
      return false;
   };
   unsafe { push(children, element) };
   true
}

pub fn div_any(div: RawDiv) -> Option<RawAnyElement> {
   let sym = SYMBOLS.get()?;
   let mut any = MaybeUninit::<RawAnyElement>::uninit();
   Builder::new(sym).write_any(div, any.as_mut_ptr());
   Some(unsafe { any.assume_init() })
}

#[expect(clippy::many_single_char_names, reason = "the HSL formula's own names")]
pub fn argb_to_hsla(argb: u32) -> [f32; 4] {
   let [alpha, r, g, b] = argb.to_be_bytes().map(|byte| f32::from(byte) / 255.0);
   let a = if alpha == 0.0 && argb != 0 {
      1.0
   } else {
      alpha
   };

   let max = r.max(g).max(b);
   let min = r.min(g).min(b);
   let delta = max - min;
   let l = f32::midpoint(max, min);

   let (h, s) = if delta == 0.0 {
      (0.0, 0.0)
   } else {
      let s = delta / (1.0 - 2.0f32.mul_add(l, -1.0).abs());
      let mut h = if (max - r).abs() < f32::EPSILON {
         ((g - b) / delta) % 6.0
      } else if (max - g).abs() < f32::EPSILON {
         (b - r) / delta + 2.0
      } else {
         (r - g) / delta + 4.0
      };
      h /= 6.0;
      if h < 0.0 {
         h += 1.0;
      }
      (h, s)
   };
   [h, s, l, a]
}

pub fn alloc_rc_box<T>(capture: Box<T>) -> Option<*mut RcInner> {
   let rc = alloc_rc_u64(0)?;
   unsafe { (&raw mut (*rc).action_id).cast::<*mut T>().write(Box::into_raw(capture)) };
   Some(rc)
}

pub fn alloc_rc_u64(value: u64) -> Option<*mut RcInner> {
   SYMBOLS.get().map(|sym| rc_u64(sym, value))
}

#[expect(
   clippy::cast_ptr_alignment,
   reason = "allocated with `RcInner`'s alignment"
)]
fn rc_u64(sym: &GpuiSymbols, value: u64) -> *mut RcInner {
   unsafe {
      let ptr = (sym.alloc_or_oom)(align_of::<RcInner>(), size_of::<RcInner>()).cast::<RcInner>();
      ptr.write(RcInner {
         strong:    1,
         weak:      1,
         action_id: value,
      });
      ptr
   }
}

#[must_use]
pub fn supports_push_any() -> bool {
   SYMBOLS.get().is_some_and(|s| s.div_push_any.is_some())
}

#[must_use]
pub fn supports_accessories() -> bool {
   SYMBOLS
      .get()
      .is_some_and(|s| s.div_push_any.is_some() && s.str_into_any.is_some())
}

pub struct Line {
   pub text:   String,
   pub color:  Option<u32>,
   pub markup: Option<Arc<crate::markup::Prepared>>,
   pub pieces: Vec<Piece>,
}

const PICTURE_LINE_PX: f32 = 15.0;

pub fn wrap_with_accessories(
   sret: *mut RawAnyElement,
   header: &[Piece],
   message: u64,
   lines: &[Line],
   tint: Option<u32>,
) -> bool {
   let Some(sym) = SYMBOLS.get() else {
      return false;
   };
   if sym.div_push_any.is_none() || sym.str_into_any.is_none() {
      return false;
   }
   let b = Builder::new(sym).zoomed();

   let mut orig = unsafe { ptr::read(sret) };

   let mut outer = b.v_stack(2.0);
   if let Some(argb) = tint {
      let hsla = argb_to_hsla(argb);
      b.style_div(&mut outer, |s| {
         s.hsla(s.at.text_color, hsla);
         let [h, sat, l, _] = hsla;
         s.solid_background([h, sat, l, 0.12]);
      });
   }
   if !b.push_any(&mut outer, &mut orig) {
      unsafe { ptr::write(sret, orig) };
      return false;
   }

   if !header.is_empty() || !lines.is_empty() {
      let mut acc_box = b.v_stack(2.0);
      b.style_div(&mut acc_box, |s| {
         let [_, right, bottom, left] = s.at.padding;
         s.length(right, gpui_rems(1.0));
         s.length(bottom, gpui_rems(0.25));
         s.length(left, gpui_rems(4.5));
      });
      if !header.is_empty() {
         acc_box = b.push_div(acc_box, inline_row(&b, header, 12.0));
      }
      acc_box = push_lines(&b, acc_box, lines, message);
      outer = b.push_div(outer, acc_box);
   }

   if let Some(argb) = tint {
      let mut bar = b.raw_div();
      b.style_div(&mut bar, |s| {
         s.set(s.at.position, POSITION_ABSOLUTE);
         s.lengths(&[s.at.inset[0], s.at.inset[2], s.at.inset[3]], gpui_px(0.0));
         s.length(s.at.size[0], gpui_px(3.0));
         s.solid_background(argb_to_hsla(argb));
      });
      outer = b.push_div(outer, bar);
   }

   b.write_any(outer, sret);
   true
}

fn push_lines(b: &Builder, mut stack: RawDiv, lines: &[Line], message: u64) -> RawDiv {
   let muted = accessory_muted();
   for Line {
      text,
      color,
      markup,
      pieces,
   } in lines
   {
      if !pieces.is_empty() {
         stack = b.push_div(stack, inline_row(b, pieces, PICTURE_LINE_PX));
         continue;
      }
      if let Some(markup) = markup {
         stack = b.push_div(stack, markup::draw(b, markup, message, *color));
         continue;
      }
      let hsla = color.map_or(muted, argb_to_hsla);
      for subline in text.lines() {
         if subline.is_empty() {
            continue;
         }
         if let Some(line_div) = b.text_line(subline, hsla, 12.0) {
            stack = b.push_div(stack, line_div);
         }
      }
   }
   stack
}

#[cfg(x86_desktop)]
pub fn lines_any(lines: &[Line], message: u64) -> Option<RawAnyElement> {
   let sym = SYMBOLS.get()?;
   sym.str_into_any?;
   let b = Builder::new(sym).zoomed();
   let mut stack = push_lines(&b, b.v_stack(2.0), lines, message);
   b.style_div(&mut stack, |s| {
      let [_, _, bottom, _] = s.at.padding;
      s.length(bottom, gpui_rems(0.125));
   });
   div_any(stack)
}

fn accessory_muted() -> [f32; 4] {
   crate::mana_theme::color_to_hsla(crate::mana_theme::velacord_palette().text_muted, Some(0.85))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
   pub text:  String,
   pub color: Option<u32>,
   pub icons: Vec<Icon>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
   pub frames:   Arc<[&'static str]>,
   pub frame_ms: u32,
   pub color:    Option<u32>,
   pub uri:      Option<Arc<str>>,
   pub radius:   u8,
   pub tip:      Option<Arc<str>>,
}

impl Icon {
   pub fn path(&self) -> &'static str {
      let at = now_ms() / u64::from(self.frame_ms.max(1));
      let len = self.frames.len() as u64;
      usize::try_from(at % len.max(1)).map_or(self.frames[0], |idx| self.frames[idx])
   }
}

struct SvgSymbols {
   new:       SvgNewFn,
   path:      SvgPathFn,
   into_any:  SvgIntoAnyFn,
   style_box: usize,
}

type RawSvg = Scratch<{ layout::SVG_CAP }>;
type SvgNewFn = unsafe extern "C" fn(*mut RawSvg, *const c_void) -> *mut RawSvg;
type SvgPathFn = unsafe extern "C" fn(*mut RawSvg, *mut RawSvg, *const u8, usize) -> *mut RawSvg;
type SvgIntoAnyFn = unsafe extern "C" fn(*mut RawAnyElement, *mut RawSvg) -> *mut RawAnyElement;

static SVG: OnceLock<SvgSymbols> = OnceLock::new();

pub fn locate_svg(ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::get("svg::svg_builders", || svg_builders(ix)).and_then(|svg| {
      Ok(SvgBuilders {
         new: sret_wrap(svg.new)?,
         path: sret_wrap(svg.path)?,
         into_any: sret_wrap(svg.into_any)?,
         ..svg
      })
   });
   let found = match located {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop gpui: {err}, icons fall back to text");
         return;
      },
   };
   if found.size > layout::SVG_CAP {
      log::warn!(
         "desktop gpui: Svg is {:#x} bytes, over {:#x}",
         found.size,
         layout::SVG_CAP
      );
      return;
   }
   let symbols = unsafe {
      SvgSymbols {
         new:       std::mem::transmute::<usize, SvgNewFn>(found.new),
         path:      std::mem::transmute::<usize, SvgPathFn>(found.path),
         into_any:  std::mem::transmute::<usize, SvgIntoAnyFn>(found.into_any),
         style_box: found.style_box,
      }
   };
   let _ = SVG.set(symbols);
   log::info!("desktop gpui: resolved Svg builders {found:x?}");
}

struct SelectSymbols {
   new:         SelectNewFn,
   options:     SelectMoveFn,
   value:       SelectMoveFn,
   into_any:    SelectIntoAnyFn,
   option_new:  OptionNewFn,
   option_push: OptionPush,
   option_size: usize,
   on_change:   usize,
}

type RawSelect = Scratch<{ layout::SCRATCH_CAP }>;
type RawVec = [usize; 3];
type SelectNewFn = unsafe extern "C" fn(*mut RawSelect, *const u8, usize) -> *mut RawSelect;
type SelectMoveFn =
   unsafe extern "C" fn(*mut RawSelect, *mut RawSelect, *mut RawVec) -> *mut RawSelect;
type SelectIntoAnyFn =
   unsafe extern "C" fn(*mut RawAnyElement, *mut RawSelect, *const c_void) -> *mut RawAnyElement;
type OptionNewFn =
   unsafe extern "C" fn(*mut RawSelect, *const u8, usize, *mut SharedString) -> *mut RawSelect;
type OptionPushFn = unsafe extern "C" fn(*mut RawVec, *mut RawSelect);
type OptionGrowFn = unsafe extern "C" fn(*mut RawVec);

enum OptionPush {
   Call(OptionPushFn),
   Inline(OptionGrowFn),
}

impl SelectSymbols {
   unsafe fn push(&self, options: &mut RawVec, option: &mut RawSelect) {
      match self.option_push {
         OptionPush::Call(push) => unsafe { push(options, option) },
         OptionPush::Inline(grow) => unsafe {
            let len = options[2];
            if len == options[0] {
               grow(options);
            }
            ptr::copy_nonoverlapping(
               ptr::from_mut(option).cast::<u8>(),
               (options[1] as *mut u8).add(len * self.option_size),
               self.option_size,
            );
            options[2] = len + 1;
         },
      }
   }
}

static SELECT: OnceLock<SelectSymbols> = OnceLock::new();

pub fn locate_select(ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::get("select::select", || select::select(ix)).and_then(|s| {
      Ok(select::Select {
         new: sret_wrap(s.new)?,
         options: sret_wrap(s.options)?,
         value: sret_wrap(s.value)?,
         into_any: sret_wrap(s.into_any)?,
         option_new: sret_wrap(s.option_new)?,
         ..s
      })
   });
   let found = match located {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop gpui: {err}, selects stay Velacord's");
         return;
      },
   };
   if found.size > layout::SCRATCH_CAP || found.option_size > layout::SCRATCH_CAP {
      log::warn!("desktop gpui: Select is {:#x} bytes, over {:#x}", found.size, layout::SCRATCH_CAP);
      return;
   }
   let symbols = unsafe {
      SelectSymbols {
         new:         std::mem::transmute::<usize, SelectNewFn>(found.new),
         options:     std::mem::transmute::<usize, SelectMoveFn>(found.options),
         value:       std::mem::transmute::<usize, SelectMoveFn>(found.value),
         into_any:    std::mem::transmute::<usize, SelectIntoAnyFn>(found.into_any),
         option_new:  std::mem::transmute::<usize, OptionNewFn>(found.option_new),
         option_push: match found.option_push {
            Push::Call(push) => {
               OptionPush::Call(std::mem::transmute::<usize, OptionPushFn>(push))
            },
            Push::Inline { grow } => {
               OptionPush::Inline(std::mem::transmute::<usize, OptionGrowFn>(grow))
            },
         },
         option_size: found.option_size,
         on_change:   found.on_change,
      }
   };
   let _ = SELECT.set(symbols);
   log::info!("desktop gpui: resolved Select builders {found:x?}");
}

pub fn native_select(
   id: &str,
   labels: &[&str],
   chosen: Option<usize>,
   vtbl: *const RcFnVtbl,
   action_id: u64,
) -> Option<RawAnyElement> {
   let sel = SELECT.get()?;
   let sym = SYMBOLS.get()?;
   let rc_ptr = alloc_rc_u64(action_id)?;
   let id = intern(id);
   let mut options: RawVec = [0, align_of::<u64>(), 0];
   for (at, label) in labels.iter().enumerate() {
      let value = intern(&at.to_string());
      let mut label = SharedString::from_str(label);
      let mut option = RawSelect::zeroed();
      unsafe {
         (sel.option_new)(&raw mut option, value.as_ptr(), value.len(), &raw mut label);
         sel.push(&mut options, &mut option);
      }
   }
   let mut value: RawVec = match chosen {
      Some(at) => {
         let text = at.to_string();
         let buf = host_alloc(text.len(), 1)?;
         unsafe { ptr::copy_nonoverlapping(text.as_ptr(), buf, text.len()) };
         [text.len(), buf as usize, text.len()]
      },
      None => [usize::MAX, 0, 0],
   };
   let mut a = RawSelect::zeroed();
   let mut b = RawSelect::zeroed();
   unsafe {
      (sel.new)(&raw mut a, id.as_ptr(), id.len());
      (sel.options)(&raw mut b, &raw mut a, &raw mut options);
      (sel.value)(&raw mut a, &raw mut b, &raw mut value);
   }
   a.put(sel.on_change, rc_ptr);
   a.put(sel.on_change + 8, vtbl);
   let mut out = MaybeUninit::<RawAnyElement>::uninit();
   unsafe {
      (sel.into_any)(out.as_mut_ptr(), &raw mut a, sym.caller_loc);
      Some(out.assume_init())
   }
}

pub unsafe fn shared_str(ss: *const SharedString) -> Option<String> {
   let bytes = unsafe {
      let ss = &*ss;
      match ss.tag {
         SharedString::STATIC => slice::from_raw_parts(ss.ptr, ss.len),
         SharedString::ARC => slice::from_raw_parts(ss.ptr.add(16), ss.len),
         len @ 0..SharedString::STATIC => {
            slice::from_raw_parts(ptr::from_ref(ss).cast::<u8>().add(1), len.into())
         },
         _ => return None,
      }
   };
   str::from_utf8(bytes).ok().map(str::to_owned)
}

struct ImgSymbols {
   new:       ImgNew,
   into_any:  ImgIntoAnyFn,
   style_box: usize,
   fit:       Option<usize>,
}

type RawImg = Scratch<{ layout::IMG_CAP }>;
type ImgNewFn = unsafe extern "C" fn(*mut RawImg, *const u8, usize) -> *mut RawImg;
type ImgNewCxFn = unsafe extern "C" fn(*mut RawImg, *const u8, usize, *mut c_void) -> *mut RawImg;
type ImgIntoAnyFn = unsafe extern "C" fn(*mut RawAnyElement, *mut RawImg) -> *mut RawAnyElement;

#[derive(Clone, Copy)]
enum ImgNew {
   Plain(ImgNewFn),
   WithCx(ImgNewCxFn),
}

static IMG: OnceLock<ImgSymbols> = OnceLock::new();

thread_local! {
   static APP: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
}

pub fn with_app<T>(app: *mut c_void, build: impl FnOnce() -> T) -> T {
   struct Guard(*mut c_void);
   impl Drop for Guard {
      fn drop(&mut self) {
         APP.set(self.0);
      }
   }
   let _guard = Guard(if app.is_null() {
      APP.get()
   } else {
      APP.replace(app)
   });
   build()
}

pub fn locate_img(ix: &crate::located::LazyIndex<'_>) {
   let Some(sym) = SYMBOLS.get() else {
      return;
   };
   let interactivity = sym.layout.div.interactivity_size;
   let found = match crate::located::get("image::img_builders", || {
      locate::image::img_builders(ix, interactivity)
   }) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop gpui: {err}, images are not drawn");
         return;
      },
   };
   if found.size > layout::IMG_CAP {
      log::warn!(
         "desktop gpui: Img is {:#x} bytes, over {:#x}",
         found.size,
         layout::IMG_CAP
      );
      return;
   }
   let entries = sret_wrap(found.new).and_then(|new| Ok((new, sret_wrap(found.into_any)?)));
   let (new, into_any) = match entries {
      Ok(entries) => entries,
      Err(err) => {
         log::warn!("desktop gpui: {err}, images are not drawn");
         return;
      },
   };
   let new = unsafe {
      if found.takes_cx {
         ImgNew::WithCx(std::mem::transmute::<usize, ImgNewCxFn>(new))
      } else {
         ImgNew::Plain(std::mem::transmute::<usize, ImgNewFn>(new))
      }
   };
   let symbols = ImgSymbols {
      new,
      into_any: unsafe { std::mem::transmute::<usize, ImgIntoAnyFn>(into_any) },
      style_box: found.style_box,
      fit: found.fit,
   };
   let _ = IMG.set(symbols);
   log::info!("desktop gpui: resolved Img builders {found:x?}");
}

pub fn image_any(source: &str, width: f32, height: f32, radius: f32) -> Option<RawAnyElement> {
   image_sized(source, gpui_px(width), gpui_px(height), gpui_px(radius))
}

pub fn image_placed(source: &str, left: f32, top: f32, width: f32, height: f32) -> Option<RawAnyElement> {
   image_styled(source, |s| {
      s.length(s.at.size[0], gpui_px(width));
      s.length(s.at.size[1], gpui_px(height));
      s.float(s.at.flex_shrink, 0.0);
      s.set(s.at.position, 1);
      s.length(s.at.inset[0], gpui_px(top));
      s.length(s.at.inset[3], gpui_px(left));
   })
}

fn image_sized(source: &str, width: u64, height: u64, radius: u64) -> Option<RawAnyElement> {
   image_styled(source, |s| {
      s.length(s.at.size[0], width);
      s.length(s.at.size[1], height);
      s.lengths(&s.at.corner_radii, radius);
      s.float(s.at.flex_shrink, 0.0);
   })
}

#[cfg(any(x86_desktop, target_os = "macos"))]
fn shared_app() -> Option<*mut c_void> {
   crate::redraw::app_on_this_thread()
}

#[cfg(not(any(x86_desktop, target_os = "macos")))]
const fn shared_app() -> Option<*mut c_void> {
   None
}

pub fn image_behind(source: &str, opacity: f32) -> Option<RawAnyElement> {
   image_over(source, opacity, [W_FULL; 2], 0.0)
}

pub fn image_over(source: &str, opacity: f32, size: [u64; 2], round: f32) -> Option<RawAnyElement> {
   const COVER: u8 = 2;
   let fit = IMG.get()?.fit?;
   let mut built = raw_image(source)?;
   unsafe { built.as_mut_ptr().cast::<u8>().add(fit).write(COVER) };
   image_done(built, |s| {
      s.length(s.at.size[0], size[0]);
      s.length(s.at.size[1], size[1]);
      s.lengths(&s.at.corner_radii, gpui_px(round));
      s.set(s.at.position, 1);
      s.length(s.at.inset[0], gpui_px(0.0));
      s.length(s.at.inset[3], gpui_px(0.0));
      s.float(s.at.opacity, opacity);
   })
}

pub fn image_within(
   source: &str,
   opacity: f32,
   size: [u64; 2],
   [left, top, wide, tall]: [u64; 4],
) -> Option<RawAnyElement> {
   const COVER: u8 = 2;
   const OVERFLOW_HIDDEN: u8 = 2;
   let fit = IMG.get()?.fit?;
   let mut built = raw_image(source)?;
   unsafe { built.as_mut_ptr().cast::<u8>().add(fit).write(COVER) };
   let mut image = image_done(built, |s| {
      s.length(s.at.size[0], wide);
      s.length(s.at.size[1], tall);
      s.set(s.at.position, 1);
      s.length(s.at.inset[0], top);
      s.length(s.at.inset[3], left);
      s.float(s.at.opacity, opacity);
   })?;
   let mut frame = raw_div()?;
   style_div(&mut frame, |s| {
      s.length(s.at.size[0], size[0]);
      s.length(s.at.size[1], size[1]);
      s.set(s.at.position, 1);
      s.length(s.at.inset[0], gpui_px(0.0));
      s.length(s.at.inset[3], gpui_px(0.0));
      s.set(s.at.overflow_x, OVERFLOW_HIDDEN);
      s.set(s.at.overflow_y, OVERFLOW_HIDDEN);
   });
   push_any(&mut frame, &mut image);
   div_any(frame)
}

pub fn color_behind(hsla: [f32; 4], inset: [f32; 4], round: f32) -> Option<RawAnyElement> {
   let builder = Builder::new(SYMBOLS.get()?);
   let mut div = builder.raw_div();
   builder.style_div(&mut div, |s| {
      s.set(s.at.position, 1);
      for (side, inset) in s.at.inset.into_iter().zip(inset) {
         s.length(side, gpui_px(inset));
      }
      s.lengths(&s.at.corner_radii, gpui_px(round));
      s.solid_background(hsla);
   });
   div_any(div)
}

fn image_styled(source: &str, styled: impl FnOnce(&Style)) -> Option<RawAnyElement> {
   image_done(raw_image(source)?, styled)
}

fn raw_image(source: &str) -> Option<RawImg> {
   let img = IMG.get()?;
   let mut built = RawImg::zeroed();
   match img.new {
      ImgNew::Plain(new) => unsafe { new(&raw mut built, source.as_ptr(), source.len()) },
      ImgNew::WithCx(new) => {
         let app = match APP.get() {
            app if !app.is_null() => app,
            _ => shared_app()?,
         };
         unsafe { new(&raw mut built, source.as_ptr(), source.len(), app) }
      },
   };
   Some(built)
}

fn image_done(mut built: RawImg, styled: impl FnOnce(&Style)) -> Option<RawAnyElement> {
   let sym = SYMBOLS.get()?;
   let img = IMG.get()?;
   let style = unsafe {
      built
         .as_mut_ptr()
         .add(img.style_box)
         .cast::<*mut u8>()
         .read_unaligned()
   };
   if !style.is_null() {
      styled(&Style {
         ptr: style,
         at:  &sym.layout.style,
      });
   }
   let mut any = MaybeUninit::<RawAnyElement>::uninit();
   unsafe {
      (img.into_any)(any.as_mut_ptr(), &raw mut built);
      Some(any.assume_init())
   }
}

pub fn svg_ready() -> bool {
   SVG.get().is_some() && SYMBOLS.get().is_some()
}

fn svg_icon(
   b: &Builder,
   svg: &SvgSymbols,
   path: &'static str,
   size: u64,
   color: [f32; 4],
) -> RawAnyElement {
   let mut fresh = RawSvg::zeroed();
   let mut icon = RawSvg::zeroed();
   unsafe {
      (svg.new)(&raw mut fresh, b.sym.caller_loc);
      (svg.path)(&raw mut icon, &raw mut fresh, path.as_ptr(), path.len());
   }
   let style = unsafe {
      icon
         .as_mut_ptr()
         .add(svg.style_box)
         .cast::<*mut u8>()
         .read_unaligned()
   };
   if !style.is_null() {
      let s = Style {
         ptr: style,
         at:  &b.sym.layout.style,
      };
      s.lengths(&s.at.size, size);
      s.float(s.at.flex_shrink, 0.0);
      s.hsla(s.at.text_color, color);
   }
   let mut any = MaybeUninit::<RawAnyElement>::uninit();
   unsafe {
      (svg.into_any)(any.as_mut_ptr(), &raw mut icon);
      any.assume_init()
   }
}

fn inline_row(b: &Builder, pieces: &[Piece], font_px: f32) -> RawDiv {
   inline_row_weighted(b, pieces, font_px, None)
}

pub const NAME_PIECE_PX: f32 = 13.0;

pub const fn icon_px(font_px: f32) -> f32 {
   font_px + 3.0
}

fn inline_row_weighted(b: &Builder, pieces: &[Piece], font_px: f32, weight: Option<f32>) -> RawDiv {
   let size = icon_px(font_px);
   let icon_size = zoomed(size);
   let mut row = b.h_row_gap(zoomed(4.0), false);
   for piece in pieces {
      let hsla = piece.color.map_or_else(accessory_muted, argb_to_hsla);
      if let Some(svg) = SVG.get().filter(|_| !piece.icons.is_empty()) {
         let mut icons = b.h_row_gap(zoomed(2.0), false);
         for icon in &piece.icons {
            let radius = zoomed(f32::from(icon.radius).min(size / 2.0));
            let image = icon
               .uri
               .as_deref()
               .and_then(|uri| image_sized(uri, icon_size, icon_size, radius));
            let mut element = image.unwrap_or_else(|| {
               if icon.frames.len() > 1 {
                  DREW_ANIMATED.set(true);
               }
               svg_icon(
                  b,
                  svg,
                  icon.path(),
                  icon_size,
                  icon.color.map_or(hsla, argb_to_hsla),
               )
            });
            b.push_any(&mut icons, &mut element);
         }
         row = b.push_div(row, icons);
      } else if !piece.text.is_empty()
         && let Some(line) = b.text_line_sized(
            &piece.text,
            hsla,
            zoomed(font_px),
            zoomed(font_px + 4.0),
            weight,
         )
      {
         row = b.push_div(row, line);
      }
   }
   row
}

thread_local! {
   static DREW_ANIMATED: Cell<bool> = const { Cell::new(false) };
}

pub fn now_ms() -> u64 {
   static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();
   u64::try_from(EPOCH.get_or_init(std::time::Instant::now).elapsed().as_millis())
      .unwrap_or(u64::MAX)
}

pub fn take_animation_drawn() -> bool {
   DREW_ANIMATED.replace(false)
}

#[cfg(x86_desktop)]
pub fn pieces_row(pieces: &[Piece]) -> Option<RawDiv> {
   let sym = SYMBOLS.get().filter(|sym| sym.str_into_any.is_some())?;
   Some(inline_row(&Builder::new(sym), pieces, NAME_PIECE_PX))
}

pub fn append_pieces(div: *mut c_void, pieces: &[Piece], lead: f32) -> bool {
   let Some(sym) = SYMBOLS.get() else {
      return false;
   };
   let Some(push) = sym.div_push_any else {
      return false;
   };
   if div.is_null() || sym.str_into_any.is_none() {
      return false;
   }
   let b = Builder::new(sym);
   let mut row = inline_row(&b, pieces, NAME_PIECE_PX);
   if lead > 0.0 {
      b.style_div(&mut row, |s| s.length(s.at.padding[3], zoomed(lead)));
   }
   let mut any = MaybeUninit::<RawAnyElement>::uninit();
   b.write_any(row, any.as_mut_ptr());
   unsafe {
      let children = div
         .cast::<u8>()
         .add(sym.layout.div.children)
         .cast::<c_void>();
      push(children, any.as_mut_ptr());
   }
   true
}

pub fn wrap_with_rows(
   sret: *mut RawAnyElement,
   drawn: bool,
   rows: &[Vec<Piece>],
   font_px: f32,
   weight: Option<f32>,
) -> bool {
   let Some(sym) = SYMBOLS.get() else {
      return false;
   };
   if sym.div_push_any.is_none() || sym.str_into_any.is_none() || rows.is_empty() {
      return false;
   }
   let b = Builder::new(sym);
   let mut outer = b.v_stack(6.0);
   if drawn {
      let mut orig = unsafe { ptr::read(sret) };
      if !b.push_any(&mut outer, &mut orig) {
         unsafe { ptr::write(sret, orig) };
         return false;
      }
   }
   for pieces in rows {
      outer = b.push_div(outer, inline_row_weighted(&b, pieces, font_px, weight));
   }
   b.write_any(outer, sret);
   true
}

fn shrinkable(s: &Style) {
   const OVERFLOW_HIDDEN: u8 = 2;
   s.length(s.at.min_size[0], gpui_px(0.0));
   s.float(s.at.flex_shrink, 1.0);
   s.set(s.at.overflow_x, OVERFLOW_HIDDEN);
}

pub fn fade(slot: *mut RawAnyElement, alpha: f32, shrink: bool) -> bool {
   let Some(sym) = SYMBOLS.get() else {
      return false;
   };
   if slot.is_null() || sym.div_push_any.is_none() {
      return false;
   }
   let b = Builder::new(sym);
   let mut row = if shrink { b.raw_div() } else { b.h_row_gap(gpui_px(0.0), false) };
   let mut original = unsafe { ptr::read(slot) };
   if !b.push_any(&mut row, &mut original) {
      unsafe { ptr::write(slot, original) };
      return false;
   }
   b.style_div(&mut row, |s| {
      s.float(s.at.opacity, alpha);
      if shrink {
         shrinkable(s);
      }
   });
   b.write_any(row, slot);
   true
}

pub fn decorate_label(slot: *mut RawAnyElement, start: &[Piece], end: &[Piece], gap: f32) -> bool {
   let Some(sym) = SYMBOLS.get() else {
      return false;
   };
   if slot.is_null() || sym.div_push_any.is_none() || sym.str_into_any.is_none() {
      return false;
   }
   let b = Builder::new(sym);
   let gap = zoomed(gap);
   let mut row = b.h_row_gap(gap, false);
   if !start.is_empty() {
      row = b.push_div(row, inline_row(&b, start, 13.0));
   }
   let mut original = unsafe { ptr::read(slot) };
   if !b.push_any(&mut row, &mut original) {
      unsafe { ptr::write(slot, original) };
      return false;
   }
   if !end.is_empty() {
      b.style_div(&mut row, shrinkable);
      let mut tail = inline_row(&b, end, 13.0);
      b.style_div(&mut tail, |s| s.float(s.at.flex_shrink, 0.0));
      let mut spread = b.h_row_gap(gap, true);
      b.style_div(&mut spread, |s| s.length(s.at.size[0], W_FULL));
      spread = b.push_div(spread, row);
      row = b.push_div(spread, tail);
   }
   b.write_any(row, slot);
   true
}

const DESKTOP_PARTIAL: &[&str] = &["hide-composer-buttons", "reviewdb"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum DesktopCompat {
   Full,
   Partial,
   Unsupported,
}

impl DesktopCompat {
   fn of(name: &str, platform: &phoenix_runtime::PluginPlatform) -> Self {
      if !platform.supported() {
         Self::Unsupported
      } else if matches!(platform, phoenix_runtime::PluginPlatform::All)
         && DESKTOP_PARTIAL.contains(&name)
      {
         Self::Partial
      } else {
         Self::Full
      }
   }

   const fn tag(self) -> Option<&'static str> {
      match self {
         Self::Full => None,
         Self::Partial => Some("Partly works on desktop"),
         Self::Unsupported => Some("Not available on desktop"),
      }
   }

   const fn colors(self) -> Option<([f32; 4], [f32; 4])> {
      match self {
         Self::Full => None,
         Self::Partial => Some(([0.10, 0.85, 0.52, 0.14], [0.11, 0.92, 0.72, 1.0])),
         Self::Unsupported => Some(([0.76, 0.72, 0.62, 0.18], [0.76, 0.86, 0.82, 1.0])),
      }
   }
}

pub fn render_velacord_page(
   sret: *mut RawAnyElement,
   window: *mut c_void,
   app: *mut c_void,
) -> bool {
   let Some(sym) = SYMBOLS.get() else {
      return false;
   };
   let b = Builder::new(sym);

   ACTIONS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clear();

   let mut ui = UI_STATE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
   ui.tab = ui.tab.or_general();
   let plugins = phoenix_runtime::plugins();
   page::render(&b, &ui, &plugins, sret, window, app);
   true
}

impl PluginFilter {
   const fn label(self) -> &'static str {
      match self {
         Self::All => "All",
         Self::Enabled => "On",
         Self::Disabled => "Off",
         Self::Unavailable => "Can't run",
         Self::New => "New",
         Self::Yours => "Mine",
      }
   }

   fn keeps(self, plugin: &phoenix_runtime::PluginInfo, facts: &plugins::Facts) -> bool {
      match self {
         Self::All => true,
         Self::Enabled => plugin.state.is_on(),
         Self::Disabled => !plugin.state.is_on(),
         Self::Unavailable => facts.problem.is_some(),
         Self::New => facts.new,
         Self::Yours => facts.yours,
      }
   }
}

impl CatalogGroup {
   const fn label(group: Option<Self>) -> &'static str {
      match group {
         None => "All",
         Some(Self::Desktop) => "Works on desktop",
         Some(Self::Partial) => "Partly works on desktop",
         Some(Self::Other) => "Not for desktop",
      }
   }

   fn of(item: &Listed) -> Self {
      match DesktopCompat::of(&item.name, &item.platform) {
         DesktopCompat::Full => Self::Desktop,
         DesktopCompat::Partial => Self::Partial,
         DesktopCompat::Unsupported => Self::Other,
      }
   }
}

fn matches_query(name: &str, description: Option<&str>, query: &str) -> bool {
   let fold = |text: &str| text.to_lowercase().replace(['-', '_'], " ");
   let name = fold(name);
   let compact = name.replace(' ', "");
   let text = format!("{name} {}", description.map_or_else(String::new, fold));
   fold(query)
      .split_whitespace()
      .all(|word| text.contains(word) || compact.contains(word))
}

#[cfg(test)]
mod tests {
   use std::collections::{BTreeMap, BTreeSet};

   use super::matches_query;

   #[test]
   fn staged_update_covers_only_the_same_release_and_plugin_contents() {
      let mut update = phoenix_runtime::update::Update {
         loader:      Some("1".to_owned()),
         loader_crcs: BTreeMap::new(),
         plugins:     vec!["example".to_owned()],
         plugin_crcs: [("example".to_owned(), 42)].into(),
         wasm:        BTreeSet::new(),
         origins:     BTreeMap::new(),
      };
      let mut installed = crate::InstalledUpdate {
         version: "1".to_owned(),
         staged:  None,
      };
      assert!(!installed.ready_for(&update));
      installed.staged = Some(update.clone());
      assert!(installed.ready_for(&update));
      update.wasm.insert("example".to_owned());
      assert!(!installed.ready_for(&update));
      update.wasm.clear();
      update.plugin_crcs.insert("example".to_owned(), 43);
      assert!(!installed.ready_for(&update));
      update.plugins.clear();
      update.plugin_crcs.clear();
      assert!(installed.ready_for(&update));
      update.loader = Some("2".to_owned());
      assert!(!installed.ready_for(&update));
   }

   #[test]
   fn search_ignores_dashes_and_word_order() {
      let desc = Some("Keeps deleted messages and edit history");
      for query in [
         "message logger",
         "messagelogger",
         "Message-Logger",
         "logger",
         "edit deleted",
         "messagelogger history",
      ] {
         assert!(matches_query("message-logger", desc, query), "{query}");
      }
      assert!(!matches_query("message-logger", desc, "typing"));
   }
}
