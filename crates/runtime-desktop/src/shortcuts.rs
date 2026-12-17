use std::sync::{
   Arc,
   Mutex,
   OnceLock,
   PoisonError,
   mpsc,
};

use phoenix_runtime::ShortcutSpec as Shortcut;

static KEYS: Mutex<Vec<(Shortcut, usize)>> = Mutex::new(Vec::new());
static WORKER: OnceLock<mpsc::Sender<Shortcut>> = OnceLock::new();
static WASM: Mutex<Vec<(u64, Shortcut)>> = Mutex::new(Vec::new());

pub fn hold_wasm(id: u64, shortcut: Shortcut) {
   hold(&shortcut);
   WASM.lock().unwrap_or_else(PoisonError::into_inner).push((id, shortcut));
}

pub fn release_wasm(id: u64) {
   let mut wasm = WASM.lock().unwrap_or_else(PoisonError::into_inner);
   let Some(at) = wasm.iter().position(|(held, _)| *held == id) else {
      return;
   };
   let (_, shortcut) = wasm.remove(at);
   drop(wasm);
   release(&shortcut);
}

pub fn hold(shortcut: &Shortcut) {
   if !native_available() {
      phoenix_ui_desktop::set_shortcut_handler(take_legacy);
   }
   let mut keys = KEYS.lock().unwrap_or_else(PoisonError::into_inner);
   match keys.iter_mut().find(|(key, _)| key == shortcut) {
      Some((_, holders)) => *holders += 1,
      None => keys.push((shortcut.clone(), 1)),
   }
}

pub fn release(shortcut: &Shortcut) {
   let mut keys = KEYS.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some((_, holders)) = keys.iter_mut().find(|(key, _)| key == shortcut) {
      *holders = holders.saturating_sub(1);
   }
   keys.retain(|&(_, holders)| holders > 0);
}

#[cfg(any(x86_desktop, target_os = "macos"))]
fn native_available() -> bool {
   crate::gpui_shortcuts::ready()
}

#[cfg(not(any(x86_desktop, target_os = "macos")))]
const fn native_available() -> bool {
   false
}

pub fn key_name(key: &str) -> Option<Arc<str>> {
   if key.is_empty() || key.len() > 32 || key.chars().any(char::is_control) {
      return None;
   }
   if !native_available() && !matches!(key.as_bytes(), [byte] if byte.is_ascii_alphanumeric()) {
      return None;
   }
   Some(key.to_ascii_lowercase().into())
}

fn take_legacy(shortcut: phoenix_ui_desktop::Shortcut) -> bool {
   if native_available() {
      return false;
   }
   let key = [shortcut.key.to_ascii_lowercase()];
   std::str::from_utf8(&key).is_ok_and(|key| {
      take(key, Modifiers {
         ctrl: shortcut.ctrl,
         shift: shortcut.shift,
         alt: shortcut.alt,
      }, false)
   })
}

#[derive(Clone, Copy)]
pub struct Modifiers {
   pub ctrl:  bool,
   pub shift: bool,
   pub alt:   bool,
}

pub fn take(key: &str, mods: Modifiers, held: bool) -> bool {
   let shortcut = KEYS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .find(|(shortcut, _)| {
         shortcut.key.eq_ignore_ascii_case(key)
            && shortcut.ctrl == mods.ctrl
            && shortcut.shift == mods.shift
            && shortcut.alt == mods.alt
      })
      .map(|(shortcut, _)| shortcut.clone());
   shortcut.is_some_and(|shortcut| held || worker().send(shortcut).is_ok())
}

fn worker() -> &'static mpsc::Sender<Shortcut> {
   WORKER.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<Shortcut>();
      let _ = std::thread::Builder::new()
         .name("velacord-shortcuts".to_owned())
         .spawn(move || {
            while let Ok(shortcut) = rx.recv() {
               if let Some(engine) = phoenix_runtime::engine() {
                  crate::js::ui::run_shortcut(&engine, &shortcut);
               }
               let ids = WASM
                  .lock()
                  .unwrap_or_else(PoisonError::into_inner)
                  .iter()
                  .filter(|(_, held)| held == &shortcut)
                  .map(|(id, _)| *id)
                  .collect::<Vec<_>>();
               for id in ids {
                  phoenix_runtime::wasm_button_pressed(id);
               }
            }
         });
      tx
   })
}

#[cfg(target_os = "linux")]
pub mod linux {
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
      sync::{
         Mutex,
         MutexGuard,
         OnceLock,
         PoisonError,
         atomic::{
            AtomicPtr,
            AtomicU32,
            Ordering,
         },
      },
   };

   use phoenix_hook::Inline;
   use phoenix_ui_desktop::Shortcut;

   type Dispatcher =
      unsafe extern "C" fn(*const c_void, *mut c_void, u32, *const c_void, *const u64) -> c_int;
   type AddDispatcher =
      unsafe extern "C" fn(*mut c_void, Dispatcher, *const c_void, *mut c_void) -> c_int;
   type GetClass = unsafe extern "C" fn(*mut c_void) -> *const c_char;
   type NextEvent = unsafe extern "C" fn(*mut c_void) -> *mut u8;

   const SHIFT: u32 = 1 << 0;
   const CONTROL: u32 = 1 << 2;
   const ALT: u32 = 1 << 3;
   const KEY_F1: u32 = 59;

   static ADD_DISPATCHER: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
   static POLL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
   static WAIT: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
   static GET_CLASS: OnceLock<GetClass> = OnceLock::new();
   static KEYBOARD: OnceLock<Dispatcher> = OnceLock::new();
   static MODIFIERS: AtomicU32 = AtomicU32::new(0);
   static HELD: AtomicU32 = AtomicU32::new(0);

   pub fn tap_modifiers() -> phoenix_runtime::TapModifiers {
      let state = MODIFIERS.load(Ordering::Relaxed);
      phoenix_runtime::TapModifiers {
         ctrl:  state & CONTROL != 0,
         shift: state & SHIFT != 0,
      }
   }

   pub fn install() {
      if let Some(xcb) = open(c"libxcb.so.1") {
         attach(xcb, c"xcb_poll_for_event", poll_detour as *const (), &POLL);
         attach(xcb, c"xcb_wait_for_event", wait_detour as *const (), &WAIT);
      }
      let Some(wayland) = open(c"libwayland-client.so.0") else {
         log::info!("shortcuts: no libwayland-client, X11 keys only");
         return;
      };
      let get_class = unsafe { libc::dlsym(wayland, c"wl_proxy_get_class".as_ptr()) };
      if get_class.is_null() {
         log::warn!("shortcuts: libwayland-client has no wl_proxy_get_class");
         return;
      }
      let _ = GET_CLASS.set(unsafe { std::mem::transmute::<*mut c_void, GetClass>(get_class) });
      attach(
         wayland,
         c"wl_proxy_add_dispatcher",
         add_dispatcher_detour as *const (),
         &ADD_DISPATCHER,
      );
   }

   fn open(name: &CStr) -> Option<*mut c_void> {
      let lib = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) };
      (!lib.is_null()).then_some(lib)
   }

   fn attach(lib: *mut c_void, name: &CStr, detour: *const (), slot: &'static AtomicPtr<c_void>) {
      let target = NonNull::new(unsafe { libc::dlsym(lib, name.as_ptr()) });
      let (Some(target), Some(detour)) = (target, NonNull::new(detour.cast_mut().cast())) else {
         log::warn!("shortcuts: {} not found", name.to_string_lossy());
         return;
      };
      match unsafe { Inline::attach_into(target, detour, slot) } {
         Ok(_) => log::info!("shortcuts: hooked {}", name.to_string_lossy()),
         Err(err) => log::warn!("shortcuts: {}: {err}", name.to_string_lossy()),
      }
   }

   fn filter(code: u32, pressed: bool, mods: u32) -> bool {
      const ROWS: [(u32, &[u8]); 4] = [
         (2, b"1234567890"),
         (16, b"QWERTYUIOP"),
         (30, b"ASDFGHJKL"),
         (44, b"ZXCVBNM"),
      ];

      if !pressed {
         return HELD
            .compare_exchange(code, 0, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok();
      }
      if HELD.load(Ordering::Relaxed) == code {
         return true;
      }
      if code == KEY_F1 && phoenix_ui_desktop::f1_taken() {
         HELD.store(code, Ordering::Relaxed);
         return true;
      }
      let Some(key) = ROWS.iter().find_map(|&(first, keys)| {
         let at = usize::try_from(code.checked_sub(first)?).ok()?;
         keys.get(at).copied()
      }) else {
         return false;
      };
      let shortcut = Shortcut {
         key,
         ctrl: mods & CONTROL != 0,
         shift: mods & SHIFT != 0,
         alt: mods & ALT != 0,
      };
      let taken = if key == b'X' && shortcut.ctrl && shortcut.shift && !shortcut.alt {
         std::thread::spawn(phoenix_ui_desktop::open_devtools);
         true
      } else {
         (shortcut.ctrl || shortcut.alt) && super::take_legacy(shortcut)
      };
      if taken {
         HELD.store(code, Ordering::Relaxed);
      }
      taken
   }

   fn next_event(connection: *mut c_void, slot: &AtomicPtr<c_void>) -> *mut u8 {
      const KEY_PRESS: u8 = 2;
      const KEY_RELEASE: u8 = 3;
      const EVDEV: u32 = 8;

      let next =
         unsafe { std::mem::transmute::<*mut c_void, NextEvent>(slot.load(Ordering::Acquire)) };
      loop {
         let event = unsafe { next(connection) };
         if event.is_null() {
            return event;
         }
         let (kind, code, state) = unsafe {
            (
               *event & 0x7F,
               u32::from(*event.add(1)),
               u32::from(event.add(28).cast::<u16>().read_unaligned()),
            )
         };
         let key = matches!(kind, KEY_PRESS | KEY_RELEASE)
            && filter(code.wrapping_sub(EVDEV), kind == KEY_PRESS, state);
         if matches!(kind, 4..=8) {
            MODIFIERS.store(state, Ordering::Relaxed);
         }
         if !key {
            unsafe { input::x11_event(event) };
            return event;
         }
         unsafe { libc::free(event.cast()) };
      }
   }

   unsafe extern "C" fn poll_detour(connection: *mut c_void) -> *mut u8 {
      next_event(connection, &POLL)
   }

   unsafe extern "C" fn wait_detour(connection: *mut c_void) -> *mut u8 {
      next_event(connection, &WAIT)
   }

   unsafe extern "C" fn add_dispatcher_detour(
      proxy: *mut c_void,
      dispatcher: Dispatcher,
      implementation: *const c_void,
      data: *mut c_void,
   ) -> c_int {
      let original = unsafe {
         std::mem::transmute::<*mut c_void, AddDispatcher>(ADD_DISPATCHER.load(Ordering::Acquire))
      };
      let class = GET_CLASS.get().and_then(|get_class| {
         unsafe {
            let class = get_class(proxy);
            (!class.is_null()).then(|| CStr::from_ptr(class))
         }
      });
      let dispatcher = match class {
         Some(class)
            if class == c"wl_keyboard"
               && ptr::fn_addr_eq(*KEYBOARD.get_or_init(|| dispatcher), dispatcher) =>
         {
            keyboard_detour
         },
         Some(class) => input::wayland_detour(class, dispatcher).unwrap_or(dispatcher),
         None => dispatcher,
      };
      unsafe { original(proxy, dispatcher, implementation, data) }
   }

   unsafe extern "C" fn keyboard_detour(
      implementation: *const c_void,
      proxy: *mut c_void,
      opcode: u32,
      message: *const c_void,
      args: *const u64,
   ) -> c_int {
      const ENTER: u32 = 1;
      const LEAVE: u32 = 2;
      const KEY: u32 = 3;
      const MODIFIERS_EVENT: u32 = 4;

      let word = |at: usize| unsafe { args.add(at).cast::<u32>().read() };
      match opcode {
         MODIFIERS_EVENT => MODIFIERS.store(word(1) | word(2), Ordering::Relaxed),
         ENTER => input::keyboard_focus(usize::try_from(unsafe { args.add(1).read() }).ok()),
         LEAVE => {
            MODIFIERS.store(0, Ordering::Relaxed);
            input::keyboard_focus(None);
         },
         KEY if filter(word(2), word(3) != 0, MODIFIERS.load(Ordering::Relaxed)) => {
            return 0;
         },
         _ => {},
      }
      let Some(dispatcher) = KEYBOARD.get() else {
         return 0;
      };
      unsafe { dispatcher(implementation, proxy, opcode, message, args) }
   }

   pub fn window_focused() -> Option<bool> {
      input::any_focused()
   }

   pub fn query_window_input(target: &str) -> Option<String> {
      let window = if let Some(addr) = target.strip_prefix("wayland:") {
         input::Window::Wayland(addr.parse().ok()?)
      } else {
         let id = target.strip_prefix("x11:")?;
         input::Window::X11(id.parse().ok()?)
      };
      let read = input::read(window);
      let down = u8::from(read.down);
      let focused = u8::from(read.focused);
      let scale = read.scale;
      Some(match read.mouse {
         Some([x, y]) => format!("{x},{y},{down},{focused},{scale}"),
         None => format!("none,{down},{focused},{scale}"),
      })
   }

   mod input {
      use super::{
         CStr,
         Dispatcher,
         Mutex,
         MutexGuard,
         OnceLock,
         PoisonError,
         c_int,
         c_void,
      };

      #[derive(Clone, Copy, PartialEq, Eq)]
      pub enum Window {
         Wayland(usize),
         X11(u32),
      }

      pub struct Input {
         pub mouse:   Option<[f32; 2]>,
         pub down:    bool,
         pub focused: bool,
         pub scale:   f32,
      }

      const REMEMBERED: usize = 8;

      struct State {
         over:          Option<Window>,
         down:          bool,
         places:        Vec<(Window, [f32; 2])>,
         focus_seen:    bool,
         focus:         Option<Window>,
         fractional:    u32,
         buffer_scales: Vec<(usize, i32)>,
      }

      impl State {
         fn moved(&mut self, window: Window, at: [f32; 2]) {
            self.places.retain(|(known, _)| *known != window);
            if self.places.len() >= REMEMBERED {
               self.places.remove(0);
            }
            self.places.push((window, at));
         }

         const fn focused(&mut self, window: Option<Window>) {
            self.focus_seen = true;
            self.focus = window;
         }
      }

      static STATE: Mutex<State> = Mutex::new(State {
         over:          None,
         down:          false,
         places:        Vec::new(),
         focus_seen:    false,
         focus:         None,
         fractional:    0,
         buffer_scales: Vec::new(),
      });
      static DISPATCHER: OnceLock<Dispatcher> = OnceLock::new();

      fn state() -> MutexGuard<'static, State> {
         STATE.lock().unwrap_or_else(PoisonError::into_inner)
      }

      pub fn read(window: Window) -> Input {
         let state = state();
         let scale = match window {
            Window::Wayland(_) if state.fractional > 0 => {
               u16::try_from(state.fractional).map_or(1.0, |scale| f32::from(scale) / 120.0)
            },
            Window::Wayland(surface) => {
               state
                  .buffer_scales
                  .iter()
                  .find(|(known, _)| *known == surface)
                  .and_then(|(_, factor)| i16::try_from(*factor).ok())
                  .map_or(1.0, f32::from)
            },
            Window::X11(_) => 1.0,
         };
         let mouse = state
            .places
            .iter()
            .find(|(known, _)| *known == window)
            .map(|(_, [x, y])| [x * scale, y * scale]);
         Input {
            mouse,
            down: state.down && state.over == Some(window),
            focused: !state.focus_seen || state.focus == Some(window),
            scale,
         }
      }

      pub fn any_focused() -> Option<bool> {
         let state = state();
         state.focus_seen.then_some(state.focus.is_some())
      }

      pub fn keyboard_focus(surface: Option<usize>) {
         state().focused(surface.filter(|surface| *surface != 0).map(Window::Wayland));
      }

      pub fn wayland_detour(class: &CStr, dispatcher: Dispatcher) -> Option<Dispatcher> {
         let detour: Dispatcher = match class.to_bytes() {
            b"wl_pointer" => pointer_detour,
            b"wl_surface" => surface_detour,
            b"wp_fractional_scale_v1" => fractional_detour,
            _ => return None,
         };
         std::ptr::fn_addr_eq(*DISPATCHER.get_or_init(|| dispatcher), dispatcher).then_some(detour)
      }

      #[expect(
         clippy::cast_precision_loss,
         reason = "surface coordinates are far below 2^24"
      )]
      fn fixed(word: u64) -> f32 {
         word_i32(word) as f32 / 256.0
      }

      #[expect(
         clippy::cast_possible_truncation,
         reason = "a 32-bit argument fills the word's low half"
      )]
      const fn word_i32(word: u64) -> i32 {
         (word as u32).cast_signed()
      }

      unsafe fn forward(
         implementation: *const c_void,
         proxy: *mut c_void,
         opcode: u32,
         message: *const c_void,
         args: *const u64,
      ) -> c_int {
         let Some(dispatcher) = DISPATCHER.get() else {
            return 0;
         };
         unsafe { dispatcher(implementation, proxy, opcode, message, args) }
      }

      unsafe extern "C" fn pointer_detour(
         implementation: *const c_void,
         proxy: *mut c_void,
         opcode: u32,
         message: *const c_void,
         args: *const u64,
      ) -> c_int {
         const ENTER: u32 = 0;
         const LEAVE: u32 = 1;
         const MOTION: u32 = 2;
         const BUTTON: u32 = 3;
         const BTN_LEFT: i32 = 0x110;

         let word = |at: usize| unsafe { args.add(at).read() };
         {
            let mut state = state();
            match opcode {
               ENTER => {
                  let surface = usize::try_from(word(1)).unwrap_or(0);
                  state.over = (surface != 0).then_some(Window::Wayland(surface));
                  state.down = false;
                  if let Some(window) = state.over {
                     state.moved(window, [fixed(word(2)), fixed(word(3))]);
                  }
               },
               LEAVE => {
                  state.over = None;
                  state.down = false;
               },
               MOTION => {
                  if let Some(window) = state.over {
                     state.moved(window, [fixed(word(1)), fixed(word(2))]);
                  }
               },
               BUTTON if word_i32(word(2)) == BTN_LEFT => state.down = word_i32(word(3)) == 1,
               _ => {},
            }
         }
         unsafe { forward(implementation, proxy, opcode, message, args) }
      }

      unsafe extern "C" fn surface_detour(
         implementation: *const c_void,
         proxy: *mut c_void,
         opcode: u32,
         message: *const c_void,
         args: *const u64,
      ) -> c_int {
         const PREFERRED_BUFFER_SCALE: u32 = 2;

         if opcode == PREFERRED_BUFFER_SCALE {
            let factor = word_i32(unsafe { args.read() });
            let surface = proxy.addr();
            let mut state = state();
            state.buffer_scales.retain(|(known, _)| *known != surface);
            if state.buffer_scales.len() >= REMEMBERED {
               state.buffer_scales.remove(0);
            }
            state.buffer_scales.push((surface, factor));
         }
         unsafe { forward(implementation, proxy, opcode, message, args) }
      }

      unsafe extern "C" fn fractional_detour(
         implementation: *const c_void,
         proxy: *mut c_void,
         opcode: u32,
         message: *const c_void,
         args: *const u64,
      ) -> c_int {
         const PREFERRED_SCALE: u32 = 0;

         if opcode == PREFERRED_SCALE {
            let scale = word_i32(unsafe { args.read() });
            state().fractional = u32::try_from(scale).unwrap_or(0);
         }
         unsafe { forward(implementation, proxy, opcode, message, args) }
      }

      pub unsafe fn x11_event(event: *const u8) {
         const BUTTON_PRESS: u8 = 4;
         const BUTTON_RELEASE: u8 = 5;
         const MOTION: u8 = 6;
         const ENTER: u8 = 7;
         const LEAVE: u8 = 8;
         const FOCUS_IN: u8 = 9;
         const FOCUS_OUT: u8 = 10;
         const GENERIC: u8 = 35;
         const LEFT: u32 = 1;
         const NOTIFY_POINTER: u8 = 5;

         let read_u8 = |at: usize| unsafe { *event.add(at) };
         let read_u16 = |at: usize| unsafe { event.add(at).cast::<u16>().read_unaligned() };
         let read_u32 = |at: usize| unsafe { event.add(at).cast::<u32>().read_unaligned() };
         let kind = read_u8(0) & 0x7F;
         let (ty, window, at, detail) = match kind {
            BUTTON_PRESS..=LEAVE => {
               let x = f32::from(read_u16(24).cast_signed());
               let y = f32::from(read_u16(26).cast_signed());
               (kind, read_u32(12), [x, y], u32::from(read_u8(1)))
            },
            FOCUS_IN | FOCUS_OUT => (kind, read_u32(4), [0.0; 2], u32::from(read_u8(1))),
            GENERIC if read_u32(4) >= 4 => {
               let ty = read_u16(8);
               let Ok(ty @ BUTTON_PRESS..=FOCUS_OUT) = u8::try_from(ty) else {
                  return;
               };
               let x = i16::try_from(read_u32(44).cast_signed() >> 16).map_or(0.0, f32::from);
               let y = i16::try_from(read_u32(48).cast_signed() >> 16).map_or(0.0, f32::from);
               let detail = if matches!(ty, FOCUS_IN | FOCUS_OUT) {
                  u32::from(read_u8(19))
               } else {
                  read_u32(16)
               };
               (ty, read_u32(24), [x, y], detail)
            },
            _ => return,
         };
         let window = Window::X11(window);
         let mut state = state();
         match ty {
            BUTTON_PRESS | BUTTON_RELEASE => {
               state.over = Some(window);
               state.moved(window, at);
               if detail == LEFT {
                  state.down = ty == BUTTON_PRESS;
               }
            },
            MOTION | ENTER => {
               state.over = Some(window);
               state.moved(window, at);
            },
            LEAVE if state.over == Some(window) => {
               state.over = None;
               state.down = false;
            },
            FOCUS_IN if detail != u32::from(NOTIFY_POINTER) => state.focused(Some(window)),
            FOCUS_OUT if detail != u32::from(NOTIFY_POINTER) && state.focus == Some(window) => {
               state.focused(None);
            },
            _ => {},
         }
      }
   }
}
