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
use phoenix_runtime::TapModifiers;
use phoenix_ui_desktop::Shortcut;

use super::input::{
   Window,
   X11,
   input,
};
use crate::detour::function_at;

const SHIFT: u32 = 1;
const CTRL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;

static DOWN: AtomicU32 = AtomicU32::new(0);
static SWALLOWED: AtomicU32 = AtomicU32::new(0);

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
      let place = self.address(name).zip(NonNull::new(detour.cast_mut().cast()));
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

pub fn tap_modifiers() -> TapModifiers {
   let down = DOWN.load(Ordering::Relaxed);
   TapModifiers {
      ctrl:  down & CTRL != 0,
      shift: down & SHIFT != 0,
   }
}

pub fn window_focused() -> Option<bool> {
   input().is_any_focused()
}

pub fn query_window_input(window: &str) -> Option<String> {
   input().describe(window)
}

fn letter(key: u32) -> Option<u8> {
   const ROWS: [(u32, &[u8]); 4] = [
      (2, b"1234567890"),
      (16, b"QWERTYUIOP"),
      (30, b"ASDFGHJKL"),
      (44, b"ZXCVBNM"),
   ];

   ROWS.iter().find_map(|&(first, row)| {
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
   const EXTENSION: u8 = 35;
   const SIZE: usize = 32;
   const COUNTER: usize = 4;

   let short = X11(unsafe { slice::from_raw_parts(event, SIZE) });
   let kind = short.kind();
   if let (KEY_PRESS | KEY_RELEASE, Some((key, down))) = (kind, short.key()) {
      return swallows(key, kind == KEY_PRESS, down);
   }
   if let (BUTTON_PRESS..=LEAVE, Some((_, down))) = (kind, short.key()) {
      DOWN.store(down, Ordering::Relaxed);
   }
   let more = if kind == EXTENSION {
      let words = unsafe { event.add(4).cast::<u32>().read_unaligned() };
      COUNTER + words as usize * 4
   } else {
      0
   };
   let whole = unsafe { slice::from_raw_parts(event, SIZE + more) };
   input().x11(&X11(whole));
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

   unsafe fn signed(self, at: usize) -> i32 {
      unsafe { self.number(at) }.cast_signed()
   }

   unsafe fn surface(self, at: usize) -> Option<usize> {
      let surface = unsafe { self.0.add(at).cast::<usize>().read() };
      (surface != 0).then_some(surface)
   }

   #[expect(
      clippy::cast_precision_loss,
      reason = "a place inside a window is far below 2^24"
   )]
   unsafe fn place(self, at: usize) -> [f32; 2] {
      const PARTS: f32 = 256.0;

      [at, at + 1].map(|at| unsafe { self.signed(at) } as f32 / PARTS)
   }
}

struct Watched {
   class:    &'static CStr,
   detour:   Dispatcher,
   swallows: unsafe fn(*mut c_void, u32, Arguments) -> bool,
   original: OnceLock<Dispatcher>,
}

impl Watched {
   const fn new(
      class: &'static CStr,
      detour: Dispatcher,
      swallows: unsafe fn(*mut c_void, u32, Arguments) -> bool,
   ) -> Self {
      Self {
         class,
         detour,
         swallows,
         original: OnceLock::new(),
      }
   }
}

static WATCHED: [Watched; 4] = [
   Watched::new(c"wl_keyboard", on_message::<0>, on_keyboard),
   Watched::new(c"wl_pointer", on_message::<1>, on_pointer),
   Watched::new(c"wl_surface", on_message::<2>, on_surface),
   Watched::new(c"wp_fractional_scale_v1", on_message::<3>, on_zoom),
];

unsafe extern "C" fn on_add_dispatcher(
   proxy: *mut c_void,
   dispatcher: Dispatcher,
   implementation: *const c_void,
   data: *mut c_void,
) -> c_int {
   let class = CLASS_OF.get().map(|class_of| unsafe { class_of(proxy) });
   let class = class.filter(|class| !class.is_null());
   let class = class.map(|class| unsafe { CStr::from_ptr(class) });
   let watched = WATCHED.iter().find(|watched| Some(watched.class) == class);
   let ours = watched.filter(|watched| {
      let known = *watched.original.get_or_init(|| dispatcher);
      ptr::fn_addr_eq(known, dispatcher)
   });
   let dispatcher = ours.map_or(dispatcher, |watched| watched.detour);
   let add: AddDispatcher = original(&ADD_DISPATCHER);
   unsafe { add(proxy, dispatcher, implementation, data) }
}

unsafe extern "C" fn on_message<const AT: usize>(
   implementation: *const c_void,
   proxy: *mut c_void,
   message: u32,
   signature: *const c_void,
   arguments: Arguments,
) -> c_int {
   let watched = &WATCHED[AT];
   let swallowed = unsafe { (watched.swallows)(proxy, message, arguments) };
   match watched.original.get() {
      Some(original) if !swallowed => unsafe {
         original(implementation, proxy, message, signature, arguments)
      },
      _ => 0,
   }
}

unsafe fn on_keyboard(_: *mut c_void, message: u32, arguments: Arguments) -> bool {
   const ENTER: u32 = 1;
   const LEAVE: u32 = 2;
   const KEY: u32 = 3;
   const MODIFIERS: u32 = 4;

   unsafe {
      match message {
         ENTER => input().focused(arguments.surface(1).map(Window::Wayland)),
         LEAVE => {
            DOWN.store(0, Ordering::Relaxed);
            input().focused(None);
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

unsafe fn on_pointer(_: *mut c_void, message: u32, arguments: Arguments) -> bool {
   const ENTER: u32 = 0;
   const LEAVE: u32 = 1;
   const MOTION: u32 = 2;
   const BUTTON: u32 = 3;
   const LEFT: u32 = 0x110;

   let mut input = input();
   unsafe {
      match message {
         ENTER => {
            input.left();
            if let Some(surface) = arguments.surface(1) {
               input.over(Window::Wayland(surface), arguments.place(2));
            }
         },
         LEAVE => input.left(),
         MOTION => input.moved(arguments.place(1)),
         BUTTON if arguments.number(2) == LEFT => input.button(arguments.number(3) == 1),
         _ => {},
      }
   }
   false
}

unsafe fn on_surface(surface: *mut c_void, message: u32, arguments: Arguments) -> bool {
   const PREFERRED_SCALE: u32 = 2;

   if message == PREFERRED_SCALE {
      let scale = i16::try_from(unsafe { arguments.signed(0) });
      input().scaled(surface.addr(), scale.unwrap_or(1));
   }
   false
}

unsafe fn on_zoom(_: *mut c_void, message: u32, arguments: Arguments) -> bool {
   const PREFERRED_SCALE: u32 = 0;

   if message == PREFERRED_SCALE {
      let zoom = u16::try_from(unsafe { arguments.number(0) });
      input().zoomed(zoom.unwrap_or(0));
   }
   false
}
