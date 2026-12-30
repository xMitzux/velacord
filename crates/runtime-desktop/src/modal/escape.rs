use std::{
   ffi::c_void,
   ptr,
   sync::OnceLock,
};

use phoenix_sigs::locate::dismiss_stack::DismissOrder;

use super::{
   list,
   stage,
};
use crate::{
   detour::{
      function_at,
      guarded,
      with_result_place,
   },
   gpui::{
      ClosureTable,
      Scratch,
      keep_data,
   },
   host::{
      WORD,
      nth_word,
   },
   located::{
      self,
      LazyMap,
   },
};

type Build = unsafe extern "C" fn(*mut u8, *const u8, usize, u8, *const u8);
type Register = unsafe extern "C" fn(*mut u8, *mut c_void, *mut c_void);

struct Stack {
   found: DismissOrder,
   ours:  ClosureTable,
}

static STACK: OnceLock<Stack> = OnceLock::new();

unsafe fn escaped(_data: *const u8, _window: *mut c_void, _app: *mut c_void) {
   guarded(|| {
      if !close_something_above() {
         stage::close_open();
      }
   });
}

fn close_something_above() -> bool {
   list::shut_menu() || crate::layout_edit::escape() || close_dm_menu()
}

#[cfg(x86_desktop)]
fn close_dm_menu() -> bool {
   !stage::is_visible() && crate::dm_list::shut_menu()
}

#[cfg(not(x86_desktop))]
const fn close_dm_menu() -> bool {
   false
}

fn place_of(word: usize, words: &[u8]) -> Option<usize> {
   let (words, _) = words.as_chunks::<WORD>();
   let at = words.iter().position(|held| *held == word.to_ne_bytes())?;
   Some(at * WORD)
}

pub fn register_escape(name: &'static str, window: *mut c_void, app: *mut c_void) {
   let Some(Stack { found, ours }) = STACK.get() else {
      return;
   };
   if window.is_null() || app.is_null() {
      return;
   }
   let closure = Scratch::<0x400>::zeroed();
   let mut entry = Scratch::<0x100>::zeroed();
   let build: Build = function_at(found.build);
   let (start, len) = (name.as_ptr(), name.len());
   unsafe { build(entry.as_mut_ptr(), start, len, found.kind, closure.as_ptr()) };
   if let Some(place) = place_of(found.on_dismiss, entry.bytes()) {
      entry.put(place, ptr::from_ref(ours));
      let register: Register = function_at(found.register);
      unsafe { register(entry.as_mut_ptr(), window, app) };
   }
}

fn stack(mut found: DismissOrder) -> Result<Stack, &'static str> {
   found.build = with_result_place(found.build)?;
   let theirs = ptr::with_exposed_provenance(found.on_dismiss);
   let [size, align] = [1, 2].map(|word| unsafe { nth_word(theirs, word * WORD) });
   let ours = ClosureTable {
      drop_in_place: keep_data as *const c_void,
      ..ClosureTable::sized(escaped as *const c_void, size, align)
   };
   Ok(Stack { found, ours })
}

pub fn hook_dismiss(ix: &LazyMap<'_>) {
   let found = located::DISMISS_STACK.get(ix);
   match found.and_then(|found| Ok(stack(found)?)) {
      Ok(stack) => {
         let kind = stack.found.kind;
         STACK.get_or_init(|| stack);
         log::info!("windows: dialogs are in mana's dismiss stack (kind {kind:#x})");
      },
      Err(err) => {
         log::warn!("windows: {err}, Escape closes what is below a dialog");
      },
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_word_is_found_where_it_starts() {
      let mut entry = Scratch::<0x40>::zeroed();
      entry.put(0x08, 0x7FF6_1234_9978_usize);
      entry.put(0x18, 0x7FF6_1234_5678_usize);
      assert_eq!(place_of(0x7FF6_1234_5678, entry.bytes()), Some(0x18));
      assert_eq!(place_of(0x1234, entry.bytes()), None);
      let mut askew = Scratch::<0x40>::zeroed();
      askew.put(0x1A, 0x7FF6_1234_5678_usize);
      assert_eq!(place_of(0x7FF6_1234_5678, askew.bytes()), None);
   }
}
