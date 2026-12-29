mod files;
mod keys;
pub mod logo;
mod notices;
#[cfg(unix)] mod quiet;
#[cfg_attr(windows, path = "windows/mod.rs")]
#[cfg_attr(target_os = "linux", path = "linux/mod.rs")]
#[cfg_attr(target_os = "macos", path = "macos/mod.rs")]
mod system;
mod tray;

use std::path::PathBuf;

pub use files::{
   Pick,
   open_url,
   pick_path,
   pick_plugin_file,
   save_path,
};
pub use keys::{
   DEVTOOLS_SHORTCUT,
   Shortcut,
   f1_taken,
   set_shortcut_handler,
   take_f1,
};
pub use notices::{
   Ask,
   NoticePowers,
   Progress,
   alert,
   ask,
   confirm,
   notify,
   notify_caps,
   progress,
   set_notification_handler,
   show_in_app,
   toast,
};
#[cfg(unix)] pub use quiet::quiet;
#[cfg(target_os = "macos")] pub use system::redraw_windows;
#[cfg(windows)]
pub use system::{
   add_user_font,
   alt_gr_down,
};
pub use tray::{
   TrayConfig,
   open_devtools,
   start_tray,
};

pub const DASHBOARD_HTML: &str = concat!(
   include_str!("devtools/head.html"),
   "<style>\n",
   include_str!("devtools/style.css"),
   "</style>\n",
   include_str!("devtools/page.html"),
   "<script type=\"module\">\n",
   include_str!("devtools/script.js"),
   "</script>\n",
);

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("desktop ui: {message}")]
   Platform { message: String },
   #[error("desktop ui: unsupported on this target")]
   Unsupported,
}

impl Error {
   fn new(message: impl Into<String>) -> Self {
      Self::Platform {
         message: message.into(),
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Autostart {
   Disabled,
   Normal,
   Minimized,
}

static CLIPBOARD_WRITER: std::sync::OnceLock<fn(&str) -> bool> = std::sync::OnceLock::new();

pub fn set_clipboard_writer(writer: fn(&str) -> bool) {
   CLIPBOARD_WRITER.get_or_init(|| writer);
}

pub fn copy(text: &str) -> Result<(), Error> {
   match CLIPBOARD_WRITER.get() {
      Some(writer) if writer(text) => Ok(()),
      _ => copy_with_tools(text),
   }
}

pub fn copy_with_tools(text: &str) -> Result<(), Error> {
   system::copy(text)
}

pub fn clipboard_text() -> Option<String> {
   system::clipboard_text()
}

pub fn can_read_clipboard() -> bool {
   system::reads_clipboard()
}

#[must_use]
pub fn launcher() -> Option<PathBuf> {
   system::launcher()
}

pub fn set_autostart(mode: Autostart) -> Result<(), Error> {
   system::set_autostart(mode)
}

pub fn claim_links() -> Result<(), Error> {
   system::claim_links()
}

pub fn claim_startup() -> Result<(), Error> {
   system::claim_startup()
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), Error> {
   std::thread::Builder::new()
      .name(name.to_owned())
      .spawn(work)
      .map(drop)
      .map_err(|err| Error::new(format!("{name}: {err}")))
}

fn in_background(name: &str, work: impl FnOnce() + Send + 'static) {
   if let Err(err) = spawn(name, work) {
      log::warn!("{err}");
   }
}

#[cfg(test)]
mod tests {
   use super::DASHBOARD_HTML;

   #[test]
   fn the_devtools_page_talks_to_every_address_it_needs() {
      assert!(DASHBOARD_HTML.contains("<title>Velacord DevTools</title>"));
      for address in ["/logs", "/http", "/plugins/reload-all"] {
         assert!(DASHBOARD_HTML.contains(&format!("'{address}")), "{address}");
      }
   }
}
