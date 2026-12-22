use std::{
   ffi::c_void,
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicPtr,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::gpui::KeyDown;

use crate::shortcuts::{self, Modifiers};

type Dispatch = unsafe fn(*mut c_void, *mut u8, *mut c_void) -> (bool, bool);
type DropEvent = unsafe fn(*mut u8);

static ORIGINAL: OnceLock<Dispatch> = OnceLock::new();
static DROP_EVENT: OnceLock<DropEvent> = OnceLock::new();
static KEY_DOWN: OnceLock<KeyDown> = OnceLock::new();
static AFTER: AtomicPtr<[u8; 1]> = AtomicPtr::new(ptr::null_mut());

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("gpui::keystroke_dispatch", || {
      phoenix_sigs::locate::gpui::keystroke_dispatch(ix)
   }) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("gpui shortcuts: {err}");
         return;
      },
   };
   let _ = KEY_DOWN.set(found.key_down);
   let _ = DROP_EVENT.set(unsafe { std::mem::transmute::<usize, DropEvent>(found.drop_event) });
   if let Some(original) = unsafe {
      crate::hook::<Dispatch>(
         image,
         found.dispatch,
         detour as *const () as usize,
         "GPUI shortcuts",
      )
   } {
      let _ = ORIGINAL.set(original);
      log::info!("gpui shortcuts: installed translated dispatch");
   }
}

pub fn ready() -> bool {
   ORIGINAL.get().is_some()
}

pub unsafe fn press(window: *mut c_void, app: *mut c_void, key: &'static [u8; 1]) -> bool {
   const NONE: usize = usize::MAX;
   let (Some(&original), Some(layout)) = (ORIGINAL.get(), KEY_DOWN.get()) else {
      return false;
   };
   let mut event = [0u8; 0x100];
   let mut put = |at: usize, word: usize| {
      event[at..at + 8].copy_from_slice(&word.to_ne_bytes());
   };
   put(0, layout.tag as usize);
   put(layout.key, 0);
   put(layout.key + 8, key.as_ptr().addr());
   put(layout.key + 16, 1);
   put(layout.key_char, NONE);
   event[if cfg!(target_os = "macos") {
      layout.platform
   } else {
      layout.control
   }] = 1;
   let (_, handled) = unsafe { original(window, event.as_mut_ptr(), app) };
   handled
}

#[cfg_attr(not(windows), expect(clippy::missing_const_for_fn, reason = "Windows checks the live keyboard state"))]
fn alt_gr() -> bool {
   #[cfg(windows)]
   {
      phoenix_ui_desktop::alt_gr_down()
   }
   #[cfg(not(windows))]
   false
}

pub fn press_after_input(key: &'static [u8; 1]) {
   AFTER.store(ptr::from_ref(key).cast_mut(), Ordering::Relaxed);
}

unsafe fn detour(window: *mut c_void, event: *mut u8, app: *mut c_void) -> (bool, bool) {
   let original = *ORIGINAL.wait();
   let layout = KEY_DOWN.wait();
   let mut copy = false;
   unsafe { crate::redraw::observe_app(app) };
   if !event.is_null() && unsafe { event.cast::<u32>().read_unaligned() } == layout.tag {
      let (ptr, len, control, alt, shift, platform, held) = unsafe {
         (
            event
               .add(layout.key + 8)
               .cast::<*const u8>()
               .read_unaligned(),
            event.add(layout.key + 16).cast::<usize>().read_unaligned(),
            event.add(layout.control).read(),
            event.add(layout.alt).read(),
            event.add(layout.shift).read(),
            event.add(layout.platform).read(),
            event.add(layout.held).read(),
         )
      };
      let (ctrl, extra_modifier) = if cfg!(target_os = "macos") {
         (platform == 1, control != 0)
      } else {
         (control == 1, platform != 0)
      };
      let bare = !ctrl && alt == 0 && shift == 0 && !extra_modifier;
      let enter =
         len == 5 && !ptr.is_null() && unsafe { std::slice::from_raw_parts(ptr, len) } == b"enter";
      copy = ctrl
         && alt == 0
         && shift == 0
         && !extra_modifier
         && len == 1
         && !ptr.is_null()
         && unsafe { ptr.read() } == b'c';
      if crate::composer_keys::wanted()
         && let Some(pressed) = unsafe { crate::composer_keys::pressed(event, layout, ctrl) }
         && matches!(
            unsafe { crate::composer_keys::handle(window, app, &pressed) },
            crate::composer_keys::Outcome::Swallow
         )
      {
         unsafe { (DROP_EVENT.wait())(event) };
         return (false, true);
      }
      if bare && enter && crate::modal::submit_on_enter(app) {
         unsafe { (DROP_EVENT.wait())(event) };
         return (false, true);
      }
      if enter
         && (bare || (ctrl && alt == 0 && shift == 0 && !extra_modifier))
         && unsafe { crate::ctrl_enter::swaps(window) }
      {
         let (at, value) = match (bare, cfg!(target_os = "macos")) {
            (true, _) => (layout.shift, 1),
            (false, true) => (layout.platform, 0),
            (false, false) => (layout.control, 0),
         };
         unsafe { event.add(at).write(value) };
         return unsafe { original(window, event, app) };
      }
      let function_key = (2..=3).contains(&len) && !ptr.is_null() && {
         let key = unsafe { std::slice::from_raw_parts(ptr, len) };
         key[0] == b'f'
            && std::str::from_utf8(&key[1..])
               .ok()
               .and_then(|number| number.parse::<u8>().ok())
               .is_some_and(|number| (1..=24).contains(&number))
      };
      let picking_key = len == 6
         && !ptr.is_null()
         && matches!(unsafe { std::slice::from_raw_parts(ptr, len) }, b"escape" | b"delete");
      if (ctrl || alt == 1 || function_key || picking_key) && !extra_modifier && !alt_gr()
         && (1..=32).contains(&len) && !ptr.is_null()
      {
         let key = unsafe { std::slice::from_raw_parts(ptr, len) };
         if std::str::from_utf8(key).is_ok_and(|key| {
            shortcuts::take(key, Modifiers {
                  ctrl,
                  shift: shift == 1,
                  alt: alt == 1,
               }, held != 0)
         }) {
            unsafe { (DROP_EVENT.wait())(event) };
            return (false, true);
         }
      }
   }
   let mut result = unsafe { original(window, event, app) };
   if copy && !result.1 && unsafe { crate::selectable::copy(app) } {
      result.1 = true;
   }
   let after = AFTER.swap(ptr::null_mut(), Ordering::Relaxed);
   unsafe {
      if let Some(key) = after.as_ref() {
         press(window, app, key);
      }
   }
   result
}
