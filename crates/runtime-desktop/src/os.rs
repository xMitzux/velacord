#[cfg(target_os = "linux")] mod linux;
#[cfg(target_os = "macos")] mod macos;
#[cfg(windows)] mod windows;

pub use phoenix_hook::x86::copy_from_process;

#[cfg(target_os = "linux")]
pub use self::linux::{
   force_redraw,
   install,
   modifiers_held,
   system,
};
#[cfg(target_os = "macos")]
pub use self::macos::{
   force_redraw,
   image_base,
   import_table,
   install,
   modifiers_held,
   system,
};
#[cfg(windows)]
pub use self::windows::{
   FORCE_UPDATE_MESSAGE,
   belongs_to_discord,
   each_window,
   force_redraw,
   hung,
   install,
   is_own,
   is_primary_down,
   modifiers_held,
   state_of_window,
   system,
};

#[cfg(not(windows))]
pub const fn hung() -> bool {
   false
}

#[cfg(not(windows))]
pub const fn is_primary_down() -> Option<bool> {
   None
}
