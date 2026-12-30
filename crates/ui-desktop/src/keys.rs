use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      Ordering::Relaxed,
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut {
   pub alt:   bool,
   pub ctrl:  bool,
   pub shift: bool,
   pub key:   u8,
}

static HANDLER: OnceLock<fn(Shortcut) -> bool> = OnceLock::new();
static F1_IS_OURS: AtomicBool = AtomicBool::new(false);

pub fn on_shortcut(handler: fn(Shortcut) -> bool) {
   HANDLER.get_or_init(|| handler);
}

pub fn claim_f1(on: bool) {
   F1_IS_OURS.store(on, Relaxed);
}

#[must_use]
pub fn is_f1_ours() -> bool {
   F1_IS_OURS.load(Relaxed)
}

#[cfg(any(windows, target_os = "macos"))]
pub fn taken_by_plugin(shortcut: Shortcut) -> bool {
   (shortcut.ctrl || shortcut.alt) && HANDLER.get().is_some_and(|handler| handler(shortcut))
}
