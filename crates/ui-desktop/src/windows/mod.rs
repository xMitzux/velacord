mod clipboard;
mod dialogs;
mod keys;
mod registry;
mod startup;
mod toast;
mod tray;
mod winrt;

use std::{
   ffi::OsStr,
   os::windows::ffi::OsStrExt as _,
};

pub use clipboard::{
   copy,
   read as clipboard_text,
};
pub use dialogs::{
   alert,
   confirm,
   open,
   pick,
};
pub use keys::is_alt_gr_pressed;
pub use startup::{
   add_user_font,
   launcher,
   open_with_system,
   own_links,
   own_startup,
};
pub use toast::{
   ask,
   caps as notify_caps,
   progress,
};
pub use tray::{
   notify,
   start as put_in_tray,
};

use crate::Error;

pub const SHORTCUT_FOR_DEVTOOLS: &str = "Ctrl+Shift+X";

pub const fn reads_clipboard() -> bool {
   true
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
   let mut units = text.as_ref().encode_wide().collect::<Vec<_>>();
   units.push(0);
   units
}

fn windows_error(call: &str) -> Error {
   Error::new(format!("{call}: {}", std::io::Error::last_os_error()))
}
