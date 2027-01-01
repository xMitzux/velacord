use std::{
   ffi::c_void,
   sync::{
      Mutex,
      MutexGuard,
      OnceLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::gpui::field_of_composer::{
   ArgsForObserver,
   FocusOfRichText,
};

use crate::{
   composer::input,
   detour::Original,
   located::{
      LazyMap,
      RICH_TEXT_FOCUS,
   },
   switches::{
      Flag,
      locked,
   },
   window_keys,
};

type FocusChanged = unsafe fn(*const u8, *const u8, *mut c_void, *mut c_void);
pub type FocusNumber = [u32; 2];

struct Recent<K, V>(Mutex<Vec<(K, V)>>);

impl<K: Copy + PartialEq, V: Copy> Recent<K, V> {
   const MOST: usize = 32;

   const fn new() -> Self {
      Self(Mutex::new(Vec::new()))
   }

   fn entries(&self) -> MutexGuard<'_, Vec<(K, V)>> {
      locked(&self.0)
   }

   fn put(&self, key: K, value: V) {
      let mut entries = self.entries();
      entries.retain(|(known, _)| *known != key);
      let too_many = (entries.len() + 1).saturating_sub(Self::MOST);
      entries.drain(..too_many);
      entries.push((key, value));
   }

   fn get(&self, key: K) -> Option<V> {
      self
         .entries()
         .iter()
         .find(|(known, _)| *known == key)
         .map(|&(_, value)| value)
   }
}

static LAYOUT: OnceLock<FocusOfRichText> = OnceLock::new();
static FOCUS_CHANGED: Original<FocusChanged> = Original::new();
static SWAPPED: Flag = Flag::off();
static EDITORS: Recent<FocusNumber, u64> = Recent::new();
static DRAWN_EDITORS: Recent<u64, bool> = Recent::new();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   match RICH_TEXT_FOCUS.get(ix) {
      Ok(layout) => {
         LAYOUT.get_or_init(|| layout);
         unsafe { FOCUS_CHANGED.at_entry(image, layout.changed, focus_changed, "ctrl-enter-send") };
      },
      Err(err) => log::warn!("ctrl-enter-send: {err}"),
   }
}

pub fn focus_known() -> bool {
   FOCUS_CHANGED.is_hooked()
}

pub fn ready() -> bool {
   focus_known() && input::located() && window_keys::ready()
}

pub fn enable(on: bool) {
   SWAPPED.turn(on);
}

pub fn editor_was_drawn(entity: u64, suggesting: bool) {
   DRAWN_EDITORS.put(entity, suggesting);
}

unsafe fn editor(
   layout: &FocusOfRichText,
   first: *const u8,
   second: *const u8,
   third: *const u8,
) -> Option<(FocusNumber, u64)> {
   let captured = layout.given == ArgsForObserver::Captures;
   let (state, holder) = if captured {
      (second, first)
   } else {
      (first, third)
   };
   if state.is_null() || holder.is_null() {
      return None;
   }
   unsafe {
      let entity = holder.byte_add(layout.editor);
      let entity = if captured {
         entity.cast::<*const u8>().read_unaligned()
      } else {
         entity
      };
      let handle = state.byte_add(layout.handle).cast::<FocusNumber>();
      Some((
         handle.read_unaligned(),
         entity.cast::<u64>().read_unaligned(),
      ))
   }
}

unsafe fn focus_changed(
   first: *const u8,
   second: *const u8,
   third: *mut c_void,
   fourth: *mut c_void,
) {
   if let Some(layout) = LAYOUT.get()
      && let Some((handle, entity)) =
         unsafe { editor(layout, first, second, third.cast_const().cast()) }
   {
      EDITORS.put(handle, entity);
   }
   let changed = FOCUS_CHANGED.function();
   unsafe { changed(first, second, third, fourth) }
}

pub unsafe fn swaps(window: *const c_void) -> bool {
   SWAPPED.is_on() && unsafe { message_box_focused(window) }
}

pub fn focus_in(window: *mut c_void) -> Option<*mut FocusNumber> {
   let layout = LAYOUT.get().filter(|_| !window.is_null())?;
   Some(window.wrapping_byte_add(layout.in_focus).cast())
}

fn suggests_in(focus: FocusNumber) -> Option<bool> {
   DRAWN_EDITORS.get(EDITORS.get(focus)?)
}

pub fn is_message_box(focus: FocusNumber) -> bool {
   suggests_in(focus).is_some()
}

pub unsafe fn message_box_focused(window: *const c_void) -> bool {
   let focused = focus_in(window.cast_mut())
      .map(|focus| unsafe { focus.read_unaligned() })
      .filter(|&[index, _]| index != 0);
   focused.and_then(suggests_in) == Some(false)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_oldest_goes_first_and_a_repeat_counts_as_new() {
      let recent = Recent::<u64, u64>::new();
      for key in 0..32 {
         recent.put(key, key);
      }
      recent.put(0, 100);
      recent.put(32, 32);
      assert_eq!(
         [recent.get(0), recent.get(1), recent.get(2), recent.get(32)],
         [Some(100), None, Some(2), Some(32)]
      );
      assert_eq!(recent.entries().len(), 32);
   }

   #[test]
   fn only_the_box_of_a_chat_counts_as_one() {
      const CHAT: FocusNumber = [90_001, 1];
      const FIELD: FocusNumber = [90_002, 1];
      EDITORS.put(CHAT, 90_011);
      EDITORS.put(FIELD, 90_012);
      editor_was_drawn(90_011, false);
      assert!(is_message_box(CHAT));
      assert!(!is_message_box(FIELD) && !is_message_box([90_003, 1]));
   }

   #[test]
   fn both_layouts_lead_to_the_editor() {
      let mut layout = FocusOfRichText {
         changed:  0,
         given:    ArgsForObserver::Context,
         editor:   8,
         handle:   16,
         in_focus: 0,
      };
      let state = [0_u64, 0, 7 | 9 << 32];
      let entity = [0_u64, 55];
      let held = [0_u64, entity.as_ptr() as u64 + 8];
      let at = |words: &[u64]| words.as_ptr().cast::<u8>();
      let nothing = std::ptr::null();
      unsafe {
         assert_eq!(
            editor(&layout, at(&state), nothing, at(&entity)),
            Some(([7, 9], 55))
         );
         assert_eq!(editor(&layout, at(&state), nothing, nothing), None);
         layout.given = ArgsForObserver::Captures;
         assert_eq!(
            editor(&layout, at(&held), at(&state), nothing),
            Some(([7, 9], 55))
         );
      }
   }
}
