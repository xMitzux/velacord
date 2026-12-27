use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      Ordering::Relaxed,
   },
};

#[cfg(target_os = "macos")]
pub const DEVTOOLS_SHORTCUT: &str = "Cmd+Shift+X";
#[cfg(not(target_os = "macos"))]
pub const DEVTOOLS_SHORTCUT: &str = "Ctrl+Shift+X";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut {
   pub key:   u8,
   pub ctrl:  bool,
   pub shift: bool,
   pub alt:   bool,
}

static HANDLER: OnceLock<fn(Shortcut) -> bool> = OnceLock::new();
static F1_IS_OURS: AtomicBool = AtomicBool::new(false);

pub fn set_shortcut_handler(handler: fn(Shortcut) -> bool) {
   HANDLER.get_or_init(|| handler);
}

pub fn take_f1(on: bool) {
   F1_IS_OURS.store(on, Relaxed);
}

#[must_use]
pub fn f1_taken() -> bool {
   F1_IS_OURS.load(Relaxed)
}

#[cfg(any(windows, target_os = "macos"))]
pub fn taken_by_plugin(shortcut: Shortcut) -> bool {
   (shortcut.ctrl || shortcut.alt) && HANDLER.get().is_some_and(|handler| handler(shortcut))
}
