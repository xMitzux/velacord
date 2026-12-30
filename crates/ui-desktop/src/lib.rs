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

pub use files::{
   Pick,
   choose_path,
   choose_plugin_file,
   choose_target,
   follow_link,
};
pub use keys::{
   Shortcut,
   claim_f1,
   is_f1_ours,
   on_shortcut,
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
   on_notification,
   progress,
   show_inside,
   toast,
};
#[cfg(unix)] pub use quiet::quiet;
#[cfg(target_os = "macos")] pub use system::repaint_windows;
pub use system::{
   SHORTCUT_FOR_DEVTOOLS,
   clipboard_text,
   copy as copy_with_tools,
   launcher,
   open_with_system,
   own_links,
   own_startup,
   reads_clipboard as can_read_clipboard,
};
#[cfg(windows)]
pub use system::{
   add_user_font,
   is_alt_gr_pressed,
};
pub use tray::{
   TrayPlan,
   bring_up_devtools,
   put_in_tray,
};

pub const DASHBOARD_PAGE: &str = concat!(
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
   #[error("trouble with the desktop: {message}")]
   Platform { message: String },
   #[error("this doesn't exist on your system")]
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

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), Error> {
   std::thread::Builder::new()
      .name(name.to_owned())
      .spawn(work)
      .map(drop)
      .map_err(|err| Error::new(format!("{name}: {err}")))
}

fn run_beside(name: &str, work: impl FnOnce() + Send + 'static) {
   if let Err(err) = spawn(name, work) {
      log::warn!("{err}");
   }
}

#[cfg(test)]
mod tests {
   use super::DASHBOARD_PAGE;

   #[test]
   fn the_devtools_page_talks_to_every_address_it_needs() {
      assert!(DASHBOARD_PAGE.contains("<title>Velacord DevTools</title>"));
      for address in ["/logs", "/http", "/plugins/reload-all"] {
         assert!(DASHBOARD_PAGE.contains(&format!("'{address}")), "{address}");
      }
   }
}
