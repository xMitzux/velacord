#[cfg(target_os = "linux")] mod linux;
#[cfg(target_os = "macos")] mod macos;
#[cfg(windows)] mod windows;

pub use phoenix_hook::x86::read_memory;

#[cfg(target_os = "linux")]
pub use self::linux::{
   force_redraw,
   install,
   system,
   tap_modifiers,
};
#[cfg(target_os = "macos")]
pub use self::macos::{
   force_redraw,
   image_base,
   import_table,
   install,
   system,
   tap_modifiers,
};
#[cfg(windows)]
pub use self::windows::{
   FORCE_UPDATE_MESSAGE,
   force_redraw,
   hung,
   install,
   primary_held,
   system,
   tap_modifiers,
};

#[cfg(not(windows))]
pub const fn hung() -> bool {
   false
}

#[cfg(not(windows))]
pub const fn primary_held() -> Option<bool> {
   None
}
