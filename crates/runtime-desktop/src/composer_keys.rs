use std::{
   ffi::c_void,
   sync::atomic::{
      AtomicBool,
      Ordering,
   },
};

use phoenix_runtime::{
   Denied,
   wasm::composer::{
      self,
      Key,
      Paste,
   },
};
use phoenix_sigs::locate::gpui::KeyPressed;

const NO_TEXT: usize = usize::MAX;
const MOST_KEY_BYTES: usize = 32;
const MOST_TEXT_BYTES: usize = 64;

static KEYS: AtomicBool = AtomicBool::new(false);
static PASTES: AtomicBool = AtomicBool::new(false);

fn available() -> bool {
   crate::window_keys::ready()
      && crate::enter_to_send::focus_known()
      && crate::composer::input::located()
}

pub fn keys(on: bool) -> Result<(), Denied> {
   if on && !available() {
      return Err(Denied::NotFoundInThisBuild);
   }
   KEYS.store(on, Ordering::Release);
   Ok(())
}

fn reads_clipboard() -> bool {
   #[cfg(all(target_os = "linux", x86_desktop))]
   if crate::clipboard::available() {
      return true;
   }
   phoenix_ui_desktop::can_read_clipboard()
}

#[cfg_attr(
   not(all(target_os = "linux", x86_desktop)),
   expect(
      unused_variables,
      reason = "only Linux reads the clipboard through Discord"
   )
)]
unsafe fn clipboard_text(app: *mut c_void) -> Option<String> {
   #[cfg(all(target_os = "linux", x86_desktop))]
   match unsafe { crate::clipboard::read(app) } {
      crate::clipboard::Read::Text(text) => return Some(text),
      crate::clipboard::Read::Other => return None,
      crate::clipboard::Read::Unavailable => {},
   }
   phoenix_ui_desktop::clipboard_text()
}

pub fn pastes(on: bool) -> Result<(), Denied> {
   if on && !(available() && reads_clipboard()) {
      return Err(Denied::NotFoundInThisBuild);
   }
   PASTES.store(on, Ordering::Release);
   Ok(())
}

pub fn wanted() -> bool {
   KEYS.load(Ordering::Acquire) || PASTES.load(Ordering::Acquire)
}

pub struct Pressed {
   pub key:   String,
   pub text:  Option<String>,
   pub ctrl:  bool,
   pub shift: bool,
   pub alt:   bool,
}

unsafe fn string_at(event: *const u8, at: usize, most: usize) -> Option<String> {
   let (capacity, bytes, len) = unsafe {
      (
         event.add(at).cast::<usize>().read_unaligned(),
         event.add(at + 8).cast::<*const u8>().read_unaligned(),
         event.add(at + 16).cast::<usize>().read_unaligned(),
      )
   };
   if capacity == NO_TEXT || bytes.is_null() || len == 0 || len > most {
      return None;
   }
   let raw = unsafe { std::slice::from_raw_parts(bytes, len) };
   std::str::from_utf8(raw).ok().map(str::to_owned)
}

pub unsafe fn pressed(event: *const u8, layout: &KeyPressed, ctrl: bool) -> Option<Pressed> {
   let key = unsafe { string_at(event, layout.name, MOST_KEY_BYTES) }?;
   let text = unsafe { string_at(event, layout.typed, MOST_TEXT_BYTES) };
   let (alt, shift) = unsafe {
      (
         event.add(layout.with.alt).read(),
         event.add(layout.with.shift).read(),
      )
   };
   Some(Pressed {
      key,
      text,
      ctrl,
      shift: shift == 1,
      alt: alt == 1,
   })
}

fn is_paste(pressed: &Pressed) -> bool {
   let plain_v = pressed.ctrl && !pressed.alt && !pressed.shift && pressed.key == "v";
   let shift_insert = pressed.shift && !pressed.ctrl && !pressed.alt && pressed.key == "insert";
   plain_v || shift_insert
}

pub enum Outcome {
   Pass,
   Swallow,
}

pub unsafe fn handle(window: *const c_void, app: *mut c_void, pressed: &Pressed) -> Outcome {
   if !wanted() || !unsafe { crate::enter_to_send::message_box_focused(window) } {
      return Outcome::Pass;
   }
   if PASTES.load(Ordering::Acquire)
      && is_paste(pressed)
      && let Some(text) = unsafe { clipboard_text(app) }
   {
      match composer::paste(&text) {
         Paste::Keep => {},
         Paste::Drop => return Outcome::Swallow,
         Paste::Replace(text) => {
            if crate::composer::input::insert_soon(&text) {
               return Outcome::Swallow;
            }
         },
      }
   }
   if KEYS.load(Ordering::Acquire) {
      let key = Key {
         key:   pressed.key.clone(),
         text:  pressed.text.clone(),
         ctrl:  pressed.ctrl,
         shift: pressed.shift,
         alt:   pressed.alt,
      };
      if !composer::key(&key) {
         return Outcome::Swallow;
      }
   }
   Outcome::Pass
}
