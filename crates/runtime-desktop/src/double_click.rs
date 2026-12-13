use std::{
   ffi::c_void,
   ptr,
   sync::{
      Mutex,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::Gesture;

use crate::{
   gpui::{
      self,
      RawAnyElement,
      RcFnVtbl,
   },
   modal,
   os::{
      DesktopOs,
      Os,
   },
};

const CLICK_COUNT: usize = 0x8;
const BUTTON: usize = 0x10;
const LEFT: u8 = 2;
const RIGHT: u8 = 3;
const PRESS_WINDOW: Duration = Duration::from_secs(2);

static ACTIVE: AtomicBool = AtomicBool::new(false);
static WASM_ACTIVE: AtomicBool = AtomicBool::new(false);
static PRESSED: Mutex<Option<(u64, Instant)>> = Mutex::new(None);
const HIDE_FOR: Duration = Duration::from_secs(1);
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

struct Pending {
   message: u64,
   item:    String,
   at:      Instant,
   window:  usize,
   app:     usize,
}

pub struct Press {
   pub item:   String,
   pub window: *mut c_void,
   pub app:    *mut c_void,
}

static ROW_PRESS_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: noop_drop as *const c_void,
   size:          0,
   align:         1,
   call_once:     row_press as *const c_void,
   call_mut:      row_press as *const c_void,
   call:          row_press as *const c_void,
   extra:         ptr::null(),
};

const unsafe extern "C" fn noop_drop(_data: *mut u8) {}

pub fn set_active(active: bool) {
   ACTIVE.store(active, Ordering::Release);
}

pub fn set_wasm_active(active: bool) {
   WASM_ACTIVE.store(active, Ordering::Release);
}

fn active() -> bool {
   ACTIVE.load(Ordering::Acquire) || WASM_ACTIVE.load(Ordering::Acquire)
}

fn wasm_item(message: u64, modifiers: phoenix_runtime::TapModifiers) -> Option<String> {
   if !WASM_ACTIVE.load(Ordering::Acquire) {
      return None;
   }
   let json = crate::rows::json(message)
      .map_or_else(|| format!("{{\"id\":\"{message}\"}}"), |json| json.to_string());
   let item = match phoenix_runtime::wasm_double_tap(&json, Some(modifiers))? {
      Gesture::Reply => "reply",
      Gesture::Edit => "edit",
   };
   Some(item.to_owned())
}

pub fn wrap_row(sret: *mut RawAnyElement, message: u64) {
   if !active() || message == 0 {
      return;
   }
   let Some(mut div) = gpui::v_stack(0.0) else {
      return;
   };
   let mut row = unsafe { ptr::read(sret) };
   if !gpui::push_any(&mut div, &mut row) {
      unsafe { ptr::write(sret, row) };
      return;
   }
   modal::listen_mouse_down(&mut div, message as *mut u8, &ROW_PRESS_VTBL);
   gpui::write_any(div, sret);
}

pub fn take_press(message: u64) -> Option<Press> {
   let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
   if pending
      .as_ref()
      .is_none_or(|held| held.message != message || held.at.elapsed() > PRESS_WINDOW)
   {
      return None;
   }
   pending.take().map(|held| {
      Press {
         item:   held.item,
         window: held.window as *mut c_void,
         app:    held.app as *mut c_void,
      }
   })
}

pub fn pressed(message: u64) {
   *PRESSED.lock().unwrap_or_else(PoisonError::into_inner) = Some((message, Instant::now()));
}

pub fn hidden(message: u64) -> bool {
   PRESSED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .is_some_and(|(held, at)| held == message && at.elapsed() < HIDE_FOR)
}

pub fn pending() -> bool {
   PENDING
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .is_some_and(|held| held.at.elapsed() <= PRESS_WINDOW)
}

pub mod pane {
   use std::{
      collections::HashMap,
      ffi::c_void,
      sync::{
         LazyLock,
         Mutex,
         OnceLock,
         PoisonError,
      },
   };

   use phoenix_sigs::locate::chat::PaneCommands;

   type Handle = [u8; HANDLE];
   const HANDLE: usize = 32;
   const TYPE_AT: usize = 16;
   const FRAME: usize = 0x1000;
   const MAX_ROWS: usize = 4096;

   type CommandFn =
      unsafe extern "C" fn(*const Handle, *const *mut u8, *const u64, *const c_void) -> usize;

   static COMMANDS: OnceLock<PaneCommands> = OnceLock::new();
   static PANES: LazyLock<Mutex<HashMap<u64, Handle>>> =
      LazyLock::new(|| Mutex::new(HashMap::new()));

   pub fn install(ix: &crate::located::LazyIndex<'_>) {
      match crate::located::PANE_COMMANDS.get(ix) {
         Ok(found) => {
            let _ = COMMANDS.set(found);
         },
         Err(err) => log::warn!("double click: {err}, replies and edits open the menu"),
      }
   }

   pub fn note(message: u64, frames: &[usize]) {
      let Some(commands) = COMMANDS.get() else {
         return;
      };
      if message == 0 {
         return;
      }
      let mut panes = PANES.lock().unwrap_or_else(PoisonError::into_inner);
      if panes.contains_key(&message) {
         return;
      }
      let found = |frame: usize| -> Option<Handle> {
         let bytes = phoenix_hook::x86::read_memory(frame, FRAME)?;
         let at = bytes
            .windows(16)
            .position(|window| window == commands.pane_type)?
            .checked_sub(TYPE_AT)?;
         Handle::try_from(bytes.get(at..at + HANDLE)?).ok()
      };
      let Some(handle) = frames
         .iter()
         .filter(|&&frame| frame != 0)
         .find_map(|&frame| found(frame))
      else {
         return;
      };
      if panes.len() >= MAX_ROWS {
         panes.clear();
      }
      panes.insert(message, handle);
   }
   pub fn run(item: &str, message: u64, window: *const c_void, app: *mut u8) -> bool {
      let Some(commands) = COMMANDS.get() else {
         return false;
      };
      let handler = match item {
         "reply" => commands.reply,
         "edit" => commands.edit,
         _ => return false,
      };
      let Some(handle) = PANES
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .get(&message)
         .copied()
      else {
         return false;
      };
      unsafe {
         let handler = std::mem::transmute::<usize, CommandFn>(handler);
         handler(
            &raw const handle,
            &raw const app,
            &raw const message,
            window,
         );
      }
      true
   }
}

unsafe fn row_press(
   data: *const u8,
   event: *mut u8,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase != modal::PHASE_CAPTURE || !modal::hovered(hitbox, window) {
         return;
      }
      let (count, button) = unsafe {
         (
            event.add(CLICK_COUNT).cast::<u64>().read_unaligned(),
            event.add(BUTTON).read(),
         )
      };
      if button == LEFT && count >= 1 && phoenix_runtime::wasm_single_taps() {
         let message = data as u64;
         if count == 1 {
            let json = crate::rows::json(message)
               .map_or_else(|| format!("{{\"id\":\"{message}\"}}"), |json| json.to_string());
            phoenix_runtime::wasm_single_tap(&json);
         }
         unsafe { modal::stop_propagation(app) };
         return;
      }
      if count != 2 || button != LEFT {
         return;
      }
      let message = data as u64;
      let modifiers = Os::tap_modifiers();
      let Some(item) = phoenix_runtime::engine()
         .and_then(|engine| crate::js::ui::double_tap(&engine, message))
         .or_else(|| wasm_item(message, modifiers))
      else {
         return;
      };
      if item == "reply" && crate::client_commands::reply(message) {
         return;
      }
      if pane::run(&item, message, window, app) {
         unsafe { modal::stop_propagation(app) };
         return;
      }
      *PENDING.lock().unwrap_or_else(PoisonError::into_inner) = Some(Pending {
         message,
         item,
         at: Instant::now(),
         window: window as usize,
         app: app as usize,
      });
      unsafe { event.add(BUTTON).write(RIGHT) };
   });
}
