use std::{
   ffi::{
      CStr,
      c_char,
      c_int,
      c_void,
   },
   num::NonZeroUsize,
   ptr,
   slice,
   sync::{
      Mutex,
      OnceLock,
      atomic::{
         AtomicPtr,
         AtomicU32,
         Ordering,
      },
   },
   thread,
};

use phoenix_runtime::TapKeys;
use phoenix_ui_desktop::Shortcut;

use super::input::{
   Focus,
   Window,
   X11,
};
use crate::{
   detour::function_in,
   library::Library,
   switches::locked,
};

const SHIFT: u32 = 1;
const CTRL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;

static DOWN: AtomicU32 = AtomicU32::new(0);
static SWALLOWED: AtomicU32 = AtomicU32::new(0);
static FOCUS: Mutex<Focus> = Mutex::new(Focus::new());

type Place = AtomicPtr<c_void>;

pub fn install() {
   if let Some(xcb) = Library::open(c"libxcb.so.1") {
      hook(&xcb, c"xcb_poll_for_event", on_poll as *const (), &POLL);
      hook(&xcb, c"xcb_wait_for_event", on_wait as *const (), &WAIT);
   }
   let Some(wayland) = Library::open(c"libwayland-client.so.0") else {
      log::info!("shortcuts: libwayland-client is missing, only X11 keys work");
      return;
   };
   let Ok(class_of) = (unsafe { wayland.get(c"wl_proxy_get_class") }) else {
      log::warn!("shortcuts: wl_proxy_get_class isn't in libwayland-client");
      return;
   };
   CLASS_OF.get_or_init(|| class_of);
   hook(
      &wayland,
      c"wl_proxy_add_dispatcher",
      on_add_dispatcher as *const (),
      &ADD_DISPATCHER,
   );
}

fn hook(library: &Library, name: &CStr, detour: *const (), original: &'static Place) {
   let hooked = unsafe { library.hook(name, detour, original) };
   let name = name.to_string_lossy();
   match hooked {
      Ok(()) => log::info!("shortcuts: following {name}"),
      Err(None) => log::warn!("shortcuts: there's no {name}"),
      Err(Some(err)) => log::warn!("shortcuts: {name}: {err}"),
   }
}

pub fn modifiers_held() -> TapKeys {
   let down = DOWN.load(Ordering::Relaxed);
   TapKeys {
      ctrl:  down & CTRL != 0,
      shift: down & SHIFT != 0,
   }
}

pub fn window_focused() -> Option<bool> {
   locked(&FOCUS).is_in_discord()
}

const fn letter(key: u32) -> Option<u8> {
   const KEYS: &[u8; 51] = b"\0\x001234567890\0\0\0\0QWERTYUIOP\0\0\0\0ASDFGHJKL\0\0\0\0\0ZXCVBNM";

   if key as usize >= KEYS.len() || KEYS[key as usize] == 0 {
      return None;
   }
   Some(KEYS[key as usize])
}

fn swallows(key: u32, pressed: bool, down: u32) -> bool {
   const F1: u32 = 59;

   if !pressed {
      let ours = SWALLOWED.compare_exchange(key, 0, Ordering::Relaxed, Ordering::Relaxed);
      return ours.is_ok();
   }
   let repeats = SWALLOWED.load(Ordering::Relaxed) == key;
   let ours = repeats || (key == F1 && phoenix_ui_desktop::is_f1_ours()) || is_shortcut(key, down);
   if ours {
      SWALLOWED.store(key, Ordering::Relaxed);
   }
   ours
}

fn is_shortcut(key: u32, down: u32) -> bool {
   let Some(key) = letter(key) else {
      return false;
   };
   let shortcut = Shortcut {
      key,
      ctrl: down & CTRL != 0,
      shift: down & SHIFT != 0,
      alt: down & ALT != 0,
   };
   if matches!((key, down & (CTRL | SHIFT | ALT)), (b'X', held) if held == CTRL | SHIFT) {
      thread::spawn(phoenix_ui_desktop::bring_up_devtools);
      return true;
   }
   (shortcut.ctrl || shortcut.alt) && super::take_from_system(shortcut)
}

type NextEvent = unsafe extern "C" fn(*mut c_void) -> *mut u8;

static POLL: Place = AtomicPtr::new(ptr::null_mut());
static WAIT: Place = AtomicPtr::new(ptr::null_mut());

unsafe extern "C" fn on_poll(connection: *mut c_void) -> *mut u8 {
   unsafe { next_event(function_in(&POLL), connection) }
}

unsafe extern "C" fn on_wait(connection: *mut c_void) -> *mut u8 {
   unsafe { next_event(function_in(&WAIT), connection) }
}

unsafe fn next_event(next: NextEvent, connection: *mut c_void) -> *mut u8 {
   loop {
      let event = unsafe { next(connection) };
      if event.is_null() || !unsafe { swallows_event(event) } {
         return event;
      }
      unsafe { libc::free(event.cast()) };
   }
}

unsafe fn swallows_event(event: *const u8) -> bool {
   const KEY_PRESS: u8 = 2;
   const KEY_RELEASE: u8 = 3;
   const BUTTON_PRESS: u8 = 4;
   const LEAVE: u8 = 8;
   const SIZE: usize = 32;

   let event = X11(unsafe { slice::from_raw_parts(event, SIZE) });
   let kind = event.kind();
   if let (KEY_PRESS | KEY_RELEASE, Some((key, down))) = (kind, event.key()) {
      return swallows(key, kind == KEY_PRESS, down);
   }
   if let (BUTTON_PRESS..=LEAVE, Some((_, down))) = (kind, event.key()) {
      DOWN.store(down, Ordering::Relaxed);
   }
   locked(&FOCUS).x11(&event);
   false
}

type ClassOf = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type Dispatcher =
   unsafe extern "C" fn(*const c_void, *mut c_void, u32, *const c_void, Arguments) -> c_int;
type AddDispatcher =
   unsafe extern "C" fn(*mut c_void, Dispatcher, *const c_void, *mut c_void) -> c_int;

static CLASS_OF: OnceLock<ClassOf> = OnceLock::new();
static ADD_DISPATCHER: Place = AtomicPtr::new(ptr::null_mut());

#[repr(transparent)]
#[derive(Clone, Copy)]
struct Arguments(*const u64);

impl Arguments {
   unsafe fn number(self, at: usize) -> u32 {
      unsafe { self.0.add(at).cast::<u32>().read() }
   }

   unsafe fn surface(self, at: usize) -> Option<usize> {
      let surface = unsafe { self.0.add(at).cast::<Option<NonZeroUsize>>().read() };
      surface.map(NonZeroUsize::get)
   }
}

static KEYBOARD: OnceLock<Dispatcher> = OnceLock::new();

unsafe extern "C" fn on_add_dispatcher(
   proxy: *mut c_void,
   dispatcher: Dispatcher,
   callback_table: *const c_void,
   data: *mut c_void,
) -> c_int {
   let class = CLASS_OF.get().map(|class_of| unsafe { class_of(proxy) });
   let class = class.filter(|class| !class.is_null());
   let is_keyboard = class.is_some_and(|class| unsafe { CStr::from_ptr(class) } == c"wl_keyboard");
   let is_ours = is_keyboard && ptr::fn_addr_eq(*KEYBOARD.get_or_init(|| dispatcher), dispatcher);
   let dispatcher = if is_ours { on_message } else { dispatcher };
   let add: AddDispatcher = function_in(&ADD_DISPATCHER);
   unsafe { add(proxy, dispatcher, callback_table, data) }
}

unsafe extern "C" fn on_message(
   callback_table: *const c_void,
   proxy: *mut c_void,
   message: u32,
   signature: *const c_void,
   arguments: Arguments,
) -> c_int {
   let is_swallowed = unsafe { on_keyboard(message, arguments) };
   match KEYBOARD.get() {
      Some(original) if !is_swallowed => unsafe {
         original(callback_table, proxy, message, signature, arguments)
      },
      _ => 0,
   }
}

unsafe fn on_keyboard(message: u32, arguments: Arguments) -> bool {
   const ENTER: u32 = 1;
   const LEAVE: u32 = 2;
   const KEY: u32 = 3;
   const MODIFIERS: u32 = 4;

   unsafe {
      match message {
         ENTER => locked(&FOCUS).moved(arguments.surface(1).map(Window::Wayland)),
         LEAVE => {
            DOWN.store(0, Ordering::Relaxed);
            locked(&FOCUS).moved(None);
         },
         KEY => {
            let (key, pressed) = (arguments.number(2), arguments.number(3) != 0);
            return swallows(key, pressed, DOWN.load(Ordering::Relaxed));
         },
         MODIFIERS => {
            let down = arguments.number(1) | arguments.number(2);
            DOWN.store(down, Ordering::Relaxed);
         },
         _ => {},
      }
   }
   false
}
