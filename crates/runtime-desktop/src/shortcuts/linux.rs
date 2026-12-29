use std::{
   ffi::{
      CStr,
      c_char,
      c_int,
      c_void,
   },
   ptr::{
      self,
      NonNull,
   },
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

use phoenix_hook::Inline;
use phoenix_runtime::TapKeys;
use phoenix_ui_desktop::Shortcut;

use super::input::{
   Focus,
   Window,
   X11,
};
use crate::{
   detour::function_at,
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
      xcb.hook(c"xcb_poll_for_event", on_poll as *const (), &POLL);
      xcb.hook(c"xcb_wait_for_event", on_wait as *const (), &WAIT);
   }
   let Some(wayland) = Library::open(c"libwayland-client.so.0") else {
      log::info!("shortcuts: no libwayland-client, X11 keys only");
      return;
   };
   let Some(class_of) = wayland.address(c"wl_proxy_get_class") else {
      log::warn!("shortcuts: libwayland-client has no wl_proxy_get_class");
      return;
   };
   CLASS_OF.get_or_init(|| function_at(class_of.addr().get()));
   wayland.hook(
      c"wl_proxy_add_dispatcher",
      on_add_dispatcher as *const (),
      &ADD_DISPATCHER,
   );
}

struct Library(NonNull<c_void>);

impl Library {
   fn open(name: &CStr) -> Option<Self> {
      NonNull::new(unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) }).map(Self)
   }

   fn address(&self, name: &CStr) -> Option<NonNull<c_void>> {
      NonNull::new(unsafe { libc::dlsym(self.0.as_ptr(), name.as_ptr()) })
   }

   fn hook(&self, name: &CStr, detour: *const (), original: &'static Place) {
      let place = self
         .address(name)
         .zip(NonNull::new(detour.cast_mut().cast()));
      let name = name.to_string_lossy();
      let Some((target, detour)) = place else {
         log::warn!("shortcuts: {name} not found");
         return;
      };
      match unsafe { Inline::attach_into(target, detour, original) } {
         Ok(_) => log::info!("shortcuts: hooked {name}"),
         Err(err) => log::warn!("shortcuts: {name}: {err}"),
      }
   }
}

fn original<F: Copy>(place: &Place) -> F {
   function_at(place.load(Ordering::Acquire).expose_provenance())
}

pub fn tap_modifiers() -> TapKeys {
   let down = DOWN.load(Ordering::Relaxed);
   TapKeys {
      ctrl:  down & CTRL != 0,
      shift: down & SHIFT != 0,
   }
}

pub fn window_focused() -> Option<bool> {
   locked(&FOCUS).is_in_discord()
}

fn letter(key: u32) -> Option<u8> {
   const ROWS: [(&[u8], u32); 4] = [
      (b"1234567890", 2),
      (b"QWERTYUIOP", 16),
      (b"ASDFGHJKL", 30),
      (b"ZXCVBNM", 44),
   ];

   ROWS.iter().find_map(|&(row, first)| {
      let at = key.checked_sub(first)?;
      row.get(at as usize).copied()
   })
}

fn swallows(key: u32, pressed: bool, down: u32) -> bool {
   const F1: u32 = 59;

   if !pressed {
      let ours = SWALLOWED.compare_exchange(key, 0, Ordering::Relaxed, Ordering::Relaxed);
      return ours.is_ok();
   }
   let repeats = SWALLOWED.load(Ordering::Relaxed) == key;
   let ours = repeats || (key == F1 && phoenix_ui_desktop::f1_taken()) || is_shortcut(key, down);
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
      thread::spawn(phoenix_ui_desktop::open_devtools);
      return true;
   }
   (shortcut.ctrl || shortcut.alt) && super::take_from_system(shortcut)
}

type NextEvent = unsafe extern "C" fn(*mut c_void) -> *mut u8;

static POLL: Place = AtomicPtr::new(ptr::null_mut());
static WAIT: Place = AtomicPtr::new(ptr::null_mut());

unsafe extern "C" fn on_poll(connection: *mut c_void) -> *mut u8 {
   unsafe { next_event(original(&POLL), connection) }
}

unsafe extern "C" fn on_wait(connection: *mut c_void) -> *mut u8 {
   unsafe { next_event(original(&WAIT), connection) }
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
      let surface = unsafe { self.0.add(at).cast::<usize>().read() };
      (surface != 0).then_some(surface)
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
   let add: AddDispatcher = original(&ADD_DISPATCHER);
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
