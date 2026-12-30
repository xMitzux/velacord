use std::{
   ffi::c_void,
   ptr,
   slice,
   sync::{
      Mutex,
      OnceLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::gpui::{
   KEY_PRESSED,
   KeyPressed,
   dispatch_of_keys,
};

use crate::{
   composer_keys::{
      self,
      Outcome,
   },
   detour::{
      Original,
      function_at,
   },
   enter_to_send,
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   modal,
   redraw,
   selectable,
   shortcuts::{
      self,
      Modifiers,
   },
   switches::locked,
};

type Dispatch = unsafe fn(*mut c_void, *mut u8, *mut c_void) -> (bool, bool);
type ReleaseEvent = unsafe fn(*mut u8);
type Letter = &'static [u8; 1];

const ON_MAC: bool = cfg!(target_os = "macos");
const TAKEN: (bool, bool) = (false, true);

static DISPATCH: Original<Dispatch> = Original::new();
static RELEASE_EVENT: OnceLock<ReleaseEvent> = OnceLock::new();
static NEXT: Mutex<Option<Letter>> = Mutex::new(None);

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("gpui::dispatch_of_keys", || dispatch_of_keys(ix));
   let Some(found) = found.or_warn("gpui shortcuts", "") else {
      return;
   };
   RELEASE_EVENT.get_or_init(|| function_at(found.drop_event));
   if unsafe { DISPATCH.at_entry(image, found.handler, on_key, "GPUI shortcuts") } {
      log::info!("shortcuts: translated keys are ready");
   }
}

pub fn ready() -> bool {
   DISPATCH.is_hooked()
}

const fn main_key(layout: &KeyPressed) -> usize {
   if ON_MAC {
      layout.with.system
   } else {
      layout.with.ctrl
   }
}

const fn other_key(layout: &KeyPressed) -> usize {
   if ON_MAC {
      layout.with.ctrl
   } else {
      layout.with.system
   }
}

fn written(layout: &KeyPressed, key: Letter) -> [u8; 256] {
   const NOTHING_TYPED: usize = usize::MAX;

   let mut event = [0; 256];
   let words = [
      (0, layout.tag as usize),
      (layout.name + 8, key.as_ptr().expose_provenance()),
      (layout.name + 16, key.len()),
      (layout.typed, NOTHING_TYPED),
   ];
   for (at, word) in words {
      event[at..at + 8].copy_from_slice(&word.to_ne_bytes());
   }
   event[main_key(layout)] = 1;
   event
}

pub unsafe fn press(window: *mut c_void, app: *mut c_void, key: Letter) -> bool {
   let Some(dispatch) = DISPATCH.known() else {
      return false;
   };
   let mut event = written(&KEY_PRESSED, key);
   let (_, handled) = unsafe { dispatch(window, event.as_mut_ptr(), app) };
   handled
}

pub fn replay_press(key: Letter) {
   *locked(&NEXT) = Some(key);
}

#[expect(
   clippy::struct_excessive_bools,
   reason = "every modifier is a key of its own"
)]
struct Stroke<'a> {
   key:   &'a [u8],
   main:  bool,
   other: bool,
   shift: bool,
   alt:   bool,
   held:  bool,
}

impl<'a> Stroke<'a> {
   unsafe fn read(event: *const u8, layout: &KeyPressed) -> Option<Self> {
      if event.is_null() || unsafe { event.cast::<u32>().read_unaligned() } != layout.tag {
         return None;
      }
      let is_down = |at| unsafe { event.add(at).read() } != 0;
      let word = |at| usize::from_ne_bytes(unsafe { event.add(at).cast::<[u8; 8]>().read() });
      let key = ptr::with_exposed_provenance::<u8>(word(layout.name + 8));
      let len = word(layout.name + 16);
      Some(Self {
         key:   if key.is_null() {
            &[]
         } else {
            unsafe { slice::from_raw_parts::<'a>(key, len) }
         },
         main:  is_down(main_key(layout)),
         other: is_down(other_key(layout)),
         shift: is_down(layout.with.shift),
         alt:   is_down(layout.with.alt),
         held:  is_down(layout.repeats),
      })
   }

   const fn is_alone(&self) -> bool {
      !self.other && !self.shift && !self.alt
   }

   fn is_enter(&self) -> bool {
      self.key == b"enter" && self.is_alone()
   }

   fn is_copy(&self) -> bool {
      self.key == b"c" && self.main && self.is_alone()
   }

   fn can_be_a_shortcut(&self) -> bool {
      let works_alone = matches!(self.key, b"escape" | b"delete") || is_function_key(self.key);
      !self.other && (self.main || self.alt || works_alone)
   }

   fn is_taken_by_a_plugin(&self) -> bool {
      const LONGEST: usize = 32;

      let modifiers = Modifiers {
         ctrl:  self.main,
         shift: self.shift,
         alt:   self.alt,
      };
      let key = str::from_utf8(self.key).ok();
      let key = key.filter(|key| (1..=LONGEST).contains(&key.len()));
      self.can_be_a_shortcut()
         && !is_alt_gr_held()
         && key.is_some_and(|key| shortcuts::take(key, modifiers, self.held))
   }
}

fn is_function_key(key: &[u8]) -> bool {
   let number = match key {
      [b'f', number @ ..] if number.len() <= 2 => str::from_utf8(number).ok(),
      _ => None,
   };
   let number = number.and_then(|number| number.parse::<u8>().ok());
   number.is_some_and(|number| (1..=24).contains(&number))
}

#[cfg(windows)]
fn is_alt_gr_held() -> bool {
   phoenix_ui_desktop::is_alt_gr_pressed()
}

#[cfg(not(windows))]
const fn is_alt_gr_held() -> bool {
   false
}

unsafe fn is_for_the_message_box(
   window: *mut c_void,
   app: *mut c_void,
   event: *const u8,
   layout: &KeyPressed,
   stroke: &Stroke<'_>,
) -> bool {
   if !composer_keys::wanted() {
      return false;
   }
   unsafe {
      let pressed = composer_keys::pressed(event, layout, stroke.main);
      pressed.is_some_and(|pressed| {
         matches!(
            composer_keys::handle(window, app, &pressed),
            Outcome::Swallow
         )
      })
   }
}

unsafe fn on_key(window: *mut c_void, event: *mut u8, app: *mut c_void) -> (bool, bool) {
   let dispatch = DISPATCH.function();
   let (layout, drop_event) = (&KEY_PRESSED, RELEASE_EVENT.wait());
   unsafe { redraw::watch_app(app) };
   let copies = if let Some(stroke) = unsafe { Stroke::read(event, layout) } {
      let submits = || stroke.is_enter() && !stroke.main && modal::enter_sends(app);
      if unsafe { is_for_the_message_box(window, app, event, layout, &stroke) } || submits() {
         unsafe { drop_event(event) };
         return TAKEN;
      }
      if stroke.is_enter() && unsafe { enter_to_send::swaps(window) } {
         let (key, down) = if stroke.main {
            (main_key(layout), 0)
         } else {
            (layout.with.shift, 1)
         };
         unsafe { event.add(key).write(down) };
         return unsafe { dispatch(window, event, app) };
      }
      if stroke.is_taken_by_a_plugin() {
         unsafe { drop_event(event) };
         return TAKEN;
      }
      stroke.is_copy()
   } else {
      false
   };

   let (stops, mut handled) = unsafe { dispatch(window, event, app) };
   if copies && !handled {
      handled = unsafe { selectable::copy(app) };
   }
   let next = locked(&NEXT).take();
   if let Some(key) = next {
      unsafe { press(window, app, key) };
   }
   (stops, handled)
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::locate::gpui::KeysThatAreHeld;

   use super::*;

   const LAYOUT: KeyPressed = KeyPressed {
      tag:     3,
      name:    8,
      typed:   32,
      with:    KeysThatAreHeld {
         ctrl:   56,
         alt:    57,
         shift:  58,
         system: 59,
      },
      repeats: 61,
   };

   fn stroke(key: &[u8], main: bool, alt: bool) -> Stroke<'_> {
      Stroke {
         key,
         main,
         other: false,
         shift: false,
         alt,
         held: false,
      }
   }

   #[test]
   fn a_written_key_reads_back() {
      let mut event = written(&LAYOUT, b"g");
      assert_eq!(event[32..40], [0xFF; 8]);
      event[LAYOUT.repeats] = 1;
      let stroke = unsafe { Stroke::read(event.as_ptr(), &LAYOUT) }.unwrap();
      assert_eq!(stroke.key, b"g");
      assert!(stroke.main && stroke.held && stroke.is_alone());
      event[main_key(&LAYOUT)] = 0;
      event[other_key(&LAYOUT)] = 1;
      let stroke = unsafe { Stroke::read(event.as_ptr(), &LAYOUT) }.unwrap();
      assert!(!stroke.main && stroke.other);
      event[0] = 4;
      assert!(unsafe { Stroke::read(event.as_ptr(), &LAYOUT) }.is_none());
      assert!(unsafe { Stroke::read(std::ptr::null(), &LAYOUT) }.is_none());
   }

   #[test]
   fn only_some_keys_work_without_a_modifier() {
      let works = |key: &[u8]| stroke(key, false, false).can_be_a_shortcut();
      for key in ["f1", "f8", "f24", "escape", "delete"] {
         assert!(works(key.as_bytes()), "{key}");
      }
      for key in ["f", "f0", "f25", "f100", "fx", "a", "enter", ""] {
         assert!(!works(key.as_bytes()), "{key}");
      }
      assert!(stroke(b"a", true, false).can_be_a_shortcut());
      assert!(stroke(b"a", false, true).can_be_a_shortcut());
      let with_the_windows_key = Stroke {
         other: true,
         ..stroke(b"a", true, false)
      };
      assert!(!with_the_windows_key.can_be_a_shortcut());
   }

   #[test]
   fn copy_and_enter_are_known_with_no_other_key() {
      assert!(stroke(b"c", true, false).is_copy());
      assert!(!stroke(b"c", true, true).is_copy());
      assert!(!stroke(b"c", false, false).is_copy());
      assert!(stroke(b"enter", true, false).is_enter());
      assert!(stroke(b"enter", false, false).is_enter());
      assert!(!stroke(b"enter", false, true).is_enter());
   }
}
