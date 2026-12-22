#[cfg(target_os = "linux")] mod linux;
#[cfg(target_os = "macos")] mod macos;
#[cfg(windows)] mod webview;
#[cfg(windows)] pub use webview::alt_gr_down;
#[cfg(windows)] mod windows;
pub mod logo;

use std::{
   path::PathBuf,
   sync::{
      Arc,
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

#[cfg(target_os = "linux")] use linux::Host as Os;
#[cfg(target_os = "macos")] use macos::Host as Os;
#[cfg(target_os = "macos")] pub use macos::input;
#[cfg(target_os = "macos")] pub use macos::redraw_windows;
#[cfg(windows)] use windows::Host as Os;

pub const DASHBOARD_HTML: &str = include_str!("dashboard.html");

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("desktop ui: {message}")]
   Platform { message: String },
   #[error("desktop ui: unsupported on this target")]
   Unsupported,
}

pub struct TrayConfig {
   pub devtools_url:     Arc<dyn Fn() -> String + Send + Sync>,
   pub plugins_dir:      PathBuf,
   pub on_reload_all:    Option<Arc<dyn Fn() + Send + Sync>>,
   pub on_check_updates: Option<Arc<dyn Fn() + Send + Sync>>,
   pub on_safe_restart:  Option<Arc<dyn Fn() + Send + Sync>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
   not(any(windows, target_os = "linux", target_os = "macos")),
   allow(dead_code, reason = "no tray backend on this target")
)]
enum TrayAction {
   OpenDevtools,
   ReloadAll,
   CheckUpdates,
   CopyUrl,
   OpenPlugins,
   SafeRestart,
}

impl TrayAction {
   #[cfg_attr(
      not(any(target_os = "linux", target_os = "macos", test)),
      expect(
         dead_code,
         reason = "the Windows menu has its own labels with hotkey hints"
      )
   )]
   const MENU: [Option<Self>; 9] = [
      Some(Self::OpenDevtools),
      None,
      Some(Self::ReloadAll),
      Some(Self::CheckUpdates),
      None,
      Some(Self::CopyUrl),
      Some(Self::OpenPlugins),
      None,
      Some(Self::SafeRestart),
   ];

   #[cfg_attr(
      not(any(target_os = "linux", target_os = "macos", test)),
      expect(
         dead_code,
         reason = "the Windows menu has its own labels with hotkey hints"
      )
   )]
   const fn label(self) -> &'static str {
      match self {
         Self::OpenDevtools => "Open DevTools",
         Self::ReloadAll => "Reload All Plugins",
         Self::CheckUpdates => "Check for Updates",
         Self::CopyUrl => "Copy DevTools URL",
         Self::OpenPlugins => "Open Plugins Folder",
         Self::SafeRestart => "Restart Without Plugins",
      }
   }

   #[cfg_attr(
      not(any(windows, target_os = "linux", target_os = "macos")),
      allow(dead_code, reason = "no tray backend on this target")
   )]
   fn run(self) {
      let Some(config) = config() else {
         return;
      };
      match self {
         Self::OpenDevtools => open_devtools(),
         Self::ReloadAll => {
            if let Some(reload) = &config.on_reload_all {
               reload();
            }
         },
         Self::CheckUpdates => {
            if let Some(check) = &config.on_check_updates {
               check();
            }
         },
         Self::SafeRestart => {
            if let Some(restart) = config.on_safe_restart.clone() {
               std::thread::spawn(move || restart());
            }
         },
         Self::CopyUrl => {
            let url = (config.devtools_url)();
            if copy(&url).is_ok() {
               Os::notify("Velacord", &format!("Copied {url}"));
            }
         },
         Self::OpenPlugins => {
            let _ = std::fs::create_dir_all(&config.plugins_dir);
            if let Err(err) = Os::open(&config.plugins_dir.to_string_lossy()) {
               log::warn!("tray: could not open the plugins folder: {err}");
            }
         },
      }
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NotifyCaps {
   pub actions:  bool,
   pub progress: bool,
}

pub struct Ask<'a> {
   pub tag:     &'a str,
   pub title:   &'a str,
   pub body:    &'a str,
   pub buttons: &'a [(&'a str, &'a str)],
}

pub struct Progress<'a> {
   pub tag:      &'a str,
   pub title:    &'a str,
   pub status:   &'a str,
   pub fraction: f32,
   pub button:   Option<(&'a str, &'a str)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Autostart {
   Disabled,
   Normal,
   Minimized,
}

trait DesktopHost {
   fn copy(_text: &str) -> Result<(), Error> {
      Err(Error::Unsupported)
   }

   fn clipboard_text() -> Option<String> {
      None
   }

   fn reads_clipboard() -> bool {
      false
   }

   fn open(_target: &str) -> Result<(), Error> {
      Err(Error::Unsupported)
   }

   fn pick_path(_pick: &Pick) -> Option<PathBuf> {
      None
   }

   fn save_path(_pick: &Pick, _name: &str) -> Option<PathBuf> {
      None
   }

   fn notify(_title: &str, _body: &str) {}

   fn notify_caps() -> NotifyCaps {
      NotifyCaps::default()
   }

   fn ask(_ask: &Ask<'_>) -> bool {
      false
   }

   fn progress(_progress: &Progress<'_>) -> bool {
      false
   }

   fn start_tray() {}

   fn alert(_title: &str, _body: &str) {}

   fn confirm(_title: &str, _body: &str) -> bool {
      false
   }

   fn launcher() -> Option<PathBuf> {
      None
   }

   fn set_autostart(_mode: Autostart) -> Result<(), Error> {
      Err(Error::Unsupported)
   }

   fn claim_links() -> Result<(), Error> {
      Err(Error::Unsupported)
   }

   fn claim_startup() -> Result<(), Error> {
      Err(Error::Unsupported)
   }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
struct Os;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl DesktopHost for Os {}

static CONFIG: OnceLock<TrayConfig> = OnceLock::new();

fn config() -> Option<&'static TrayConfig> {
   CONFIG.get()
}

pub fn start_tray(config: TrayConfig) {
   let _ = CONFIG.set(config);
   Os::start_tray();
}

pub const DEVTOOLS_SHORTCUT: &str = if cfg!(target_os = "macos") {
   "Cmd+Shift+X"
} else {
   "Ctrl+Shift+X"
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut {
   pub key:   u8,
   pub ctrl:  bool,
   pub shift: bool,
   pub alt:   bool,
}

static SHORTCUT_HANDLER: OnceLock<fn(Shortcut) -> bool> = OnceLock::new();

pub fn set_shortcut_handler(handler: fn(Shortcut) -> bool) {
   let _ = SHORTCUT_HANDLER.set(handler);
}

#[cfg(any(windows, target_os = "macos"))]
fn take_shortcut(shortcut: Shortcut) -> bool {
   SHORTCUT_HANDLER
      .get()
      .is_some_and(|handler| handler(shortcut))
}

static TAKE_F1: AtomicBool = AtomicBool::new(false);

pub fn take_f1(on: bool) {
   TAKE_F1.store(on, Ordering::Relaxed);
}

#[must_use]
pub fn f1_taken() -> bool {
   TAKE_F1.load(Ordering::Relaxed)
}

pub fn open_devtools() {
   if let Some(config) = config() {
      open_page(&(config.devtools_url)());
   }
}

fn open_page(url: &str) {
   if let Err(err) = open_url(url) {
      log::warn!("desktop ui: could not open {url}: {err}");
   }
}

static CLIPBOARD_WRITER: OnceLock<fn(&str) -> bool> = OnceLock::new();

pub fn set_clipboard_writer(writer: fn(&str) -> bool) {
   let _ = CLIPBOARD_WRITER.set(writer);
}

pub fn copy(text: &str) -> Result<(), Error> {
   if CLIPBOARD_WRITER.get().is_some_and(|writer| writer(text)) {
      return Ok(());
   }
   Os::copy(text)
}

pub fn copy_with_tools(text: &str) -> Result<(), Error> {
   Os::copy(text)
}

pub fn clipboard_text() -> Option<String> {
   Os::clipboard_text()
}

pub fn can_read_clipboard() -> bool {
   Os::reads_clipboard()
}

pub struct Pick {
   pub title:      &'static str,
   pub label:      &'static str,
   pub extensions: &'static [&'static str],
}

impl Pick {
   pub const PLUGIN: Self = Self {
      title:      "Install Velacord Plugin (.js, .wasm)",
      label:      "Velacord Plugins",
      extensions: &["js", "wasm"],
   };
   pub const THEME: Self = Self {
      title:      "Import Velacord Theme (.css, .json)",
      label:      "Themes",
      extensions: &["css", "json"],
   };
   pub const PICTURE: Self = Self {
      title:      "Choose a Background Picture",
      label:      "Pictures",
      extensions: &["png", "jpg", "jpeg", "webp"],
   };
   pub const DESIGN: Self = Self {
      title:      "Open a Velacord Design",
      label:      "Velacord Designs",
      extensions: &["velatheme"],
   };
   pub const SAVE_DESIGN: Self = Self {
      title: "Save Your Design",
      ..Self::DESIGN
   };
   pub const ANY: Self = Self {
      title:      "Choose a File for the Command",
      label:      "All Files",
      extensions: &[],
   };

   #[cfg_attr(
      not(any(target_os = "linux", windows)),
      expect(
         dead_code,
         reason = "only the Linux and Windows pickers take glob patterns"
      )
   )]
   fn patterns(&self) -> Vec<String> {
      if self.extensions.is_empty() {
         return vec!["*".to_owned()];
      }
      self.extensions.iter().map(|ext| format!("*.{ext}")).collect()
   }
}

#[must_use]
pub fn pick_path(pick: &Pick) -> Option<PathBuf> {
   Os::pick_path(pick)
}

#[must_use]
pub fn save_path(pick: &Pick, name: &str) -> Option<PathBuf> {
   Os::save_path(pick, name)
}

#[must_use]
pub fn pick_plugin_file() -> Option<(String, Vec<u8>)> {
   let path = Os::pick_path(&Pick::PLUGIN)?;
   let name = path.file_name()?.to_string_lossy().into_owned();
   let bytes = std::fs::read(&path).ok()?;
   Some((name, bytes))
}

pub fn open_url(url: &str) -> Result<(), Error> {
   if !url.starts_with("https://") && !url.starts_with("http://") && !url.starts_with("discord://")
   {
      return Err(Error::Platform {
         message: format!("refusing to open non-web URL: {url}"),
      });
   }
   Os::open(url)
}

type InApp = Box<dyn Fn(&str, Option<&str>) -> bool + Send + Sync>;

static IN_APP: OnceLock<InApp> = OnceLock::new();

pub fn show_in_app(show: impl Fn(&str, Option<&str>) -> bool + Send + Sync + 'static) {
   let _ = IN_APP.set(Box::new(show));
}

fn in_app(title: &str, body: Option<&str>) -> bool {
   IN_APP.get().is_some_and(|show| show(title, body))
}

pub fn alert(title: &str, body: &str) {
   log::warn!("[alert] {title}: {body}");
   Os::alert(title, body);
}

#[must_use]
pub fn confirm(title: &str, body: &str) -> bool {
   Os::confirm(title, body)
}

#[must_use]
pub fn launcher() -> Option<PathBuf> {
   Os::launcher()
}

pub fn set_autostart(mode: Autostart) -> Result<(), Error> {
   Os::set_autostart(mode)
}

pub fn claim_links() -> Result<(), Error> {
   Os::claim_links()
}

pub fn claim_startup() -> Result<(), Error> {
   Os::claim_startup()
}

#[cfg(windows)]
pub fn add_user_font(name: &str, path: &std::path::Path) -> Result<(), Error> {
   windows::add_user_font(name, path)
}

static NOTIFICATION_HANDLER: OnceLock<fn(&str, &str)> = OnceLock::new();

pub fn set_notification_handler(handler: fn(&str, &str)) {
   let _ = NOTIFICATION_HANDLER.set(handler);
}

#[cfg_attr(
   not(any(windows, target_os = "linux")),
   expect(dead_code, reason = "no backend with buttons on this target")
)]
fn pressed(tag: &str, button: &str) {
   log::info!("[notification] {tag}: {button}");
   if let Some(&handler) = NOTIFICATION_HANDLER.get() {
      let (tag, button) = (tag.to_owned(), button.to_owned());
      let _ = std::thread::Builder::new()
         .name("velacord-notification".to_owned())
         .spawn(move || handler(&tag, &button));
   }
}

#[must_use]
pub fn notify_caps() -> NotifyCaps {
   Os::notify_caps()
}

#[must_use]
pub fn ask(ask: &Ask<'_>) -> bool {
   log::info!("[ask] {}: {}", ask.title, ask.body);
   Os::notify_caps().actions && Os::ask(ask)
}

#[must_use]
pub fn progress(progress: &Progress<'_>) -> bool {
   Os::notify_caps().progress && Os::progress(progress)
}

pub fn toast(message: &str) {
   log::info!("[toast] {message}");
   if !in_app(message, None) {
      Os::notify("Velacord", message);
   }
}

pub fn notify(title: &str, body: Option<&str>) {
   match body {
      Some(body) if !body.is_empty() => {
         log::info!("[notify] {title}: {body}");
         if !in_app(title, Some(body)) {
            Os::notify(title, body);
         }
      },
      _ => {
         log::info!("[notify] {title}");
         if !in_app(title, None) {
            Os::notify("Velacord", title);
         }
      },
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn rejects_unsafe_url_schemes() {
      assert!(open_url("file:///C:/Windows/notepad.exe").is_err());
      assert!(open_url("javascript:alert(1)").is_err());
   }

   #[test]
   fn tray_menu_lists_every_action_once() {
      let actions = TrayAction::MENU.iter().flatten().collect::<Vec<_>>();
      assert_eq!(actions.len(), 6);
      for (at, action) in actions.iter().enumerate() {
         assert!(!actions[at + 1..].contains(action));
         assert_ne!(action.label(), "");
      }
   }

   #[test]
   fn dashboard_html_is_embedded() {
      assert!(DASHBOARD_HTML.contains("<title>Velacord"));
      assert!(DASHBOARD_HTML.contains("/eval"));
      assert!(DASHBOARD_HTML.contains("/logs"));
   }
}
