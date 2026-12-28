#[cfg(target_os = "linux")] mod linux;
#[cfg(target_os = "macos")] mod macos;
#[cfg(windows)] mod windows;

pub use phoenix_hook::x86::read_memory;

#[cfg(all(target_os = "linux", x86_desktop))] pub use self::linux::frame_again;
#[cfg(target_os = "linux")]
pub use self::linux::{
   force_redraw,
   install,
   request_frames,
   system,
   tap_modifiers,
};
#[cfg(target_os = "macos")]
pub use self::macos::{
   force_redraw,
   image_base,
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

#[cfg(not(target_os = "linux"))]
pub fn request_frames() {
   force_redraw(0);
}

#[cfg(not(windows))]
pub const fn hung() -> bool {
   false
}

#[cfg(not(windows))]
pub const fn primary_held() -> Option<bool> {
   None
}
