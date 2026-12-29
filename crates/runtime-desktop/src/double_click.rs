use std::{
   ffi::c_void,
   panic,
   ptr,
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   Gesture,
   wasm_double_tap,
   wasm_single_tap,
   wasm_single_taps,
};

use crate::{
   client_commands,
   gpui::{
      self,
      ClosureTable,
      RawElement,
   },
   modal,
   os,
   rows,
   switches::Flag,
};

const STILL_WANTED: Duration = Duration::from_secs(2);
const MENU_STAYS_HIDDEN: Duration = Duration::from_secs(1);

static ACTIVE: Flag = Flag::off();
static LAST: Mutex<Last> = Mutex::new(Last {
   menu:   None,
   hidden: None,
});
static ROW: ClosureTable = ClosureTable::zst(row_pressed as *const c_void);

struct Last {
   menu:   Option<Waiting>,
   hidden: Option<(u64, Instant)>,
}

struct Waiting {
   message: u64,
   since:   Instant,
   item:    &'static str,
   window:  usize,
   app:     usize,
}

impl Waiting {
   fn is_fresh(&self) -> bool {
      self.since.elapsed() <= STILL_WANTED
   }
}

pub struct Press {
   pub app:    *mut c_void,
   pub window: *mut c_void,
   pub item:   String,
}

fn last() -> MutexGuard<'static, Last> {
   LAST.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set_active(active: bool) {
   ACTIVE.turn(active);
}

pub fn wrap_row(row: *mut RawElement, message: u64) {
   if message == 0 || !ACTIVE.is_on() {
      return;
   }
   if let Some(mut around) = gpui::v_stack(0.0) {
      let mut inner = unsafe { row.read() };
      if gpui::push_any(&mut around, &mut inner) {
         modal::listen_mouse_down(
            &mut around,
            ptr::without_provenance_mut(message as usize),
            &ROW,
         );
         gpui::write_any(around, row);
      } else {
         unsafe { row.write(inner) };
      }
   }
}

pub fn pending() -> bool {
   last().menu.as_ref().is_some_and(Waiting::is_fresh)
}

pub fn take_press(message: u64) -> Option<Press> {
   let waiting = last()
      .menu
      .take_if(|waiting| waiting.message == message && waiting.is_fresh())?;
   Some(Press {
      item:   waiting.item.to_owned(),
      window: waiting.window as *mut c_void,
      app:    waiting.app as *mut c_void,
   })
}

pub fn pressed(message: u64) {
   last().hidden = Some((message, Instant::now()));
}

pub fn hidden(message: u64) -> bool {
   let hidden = last().hidden;
   hidden.is_some_and(|(id, since)| id == message && since.elapsed() < MENU_STAYS_HIDDEN)
}

fn described(message: u64) -> String {
   rows::json(message).map_or_else(
      || format!(r#"{{"id":"{message}"}}"#),
      |json| json.to_string(),
   )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Meaning {
   Single { first: bool },
   Double,
   Nothing,
}

const fn meaning(left: bool, clicks: u64, singles: bool) -> Meaning {
   match clicks {
      _ if !left => Meaning::Nothing,
      1.. if singles => Meaning::Single { first: clicks == 1 },
      2 => Meaning::Double,
      _ => Meaning::Nothing,
   }
}

const unsafe fn click(event: *mut u8) -> (u64, *mut u8) {
   unsafe {
      (
         event.byte_add(8).cast::<u64>().read_unaligned(),
         event.byte_add(16),
      )
   }
}

fn answer(message: u64, window: *const c_void, app: *mut u8) -> Option<&'static str> {
   if !ACTIVE.is_on() {
      return None;
   }
   let item = match wasm_double_tap(&described(message), Some(os::tap_modifiers()))? {
      Gesture::Reply if client_commands::reply(message) => return None,
      Gesture::Reply => "reply",
      Gesture::Edit => "edit",
   };
   if pane::run(item, message, window, app) {
      unsafe { modal::stop_propagation(app) };
      return None;
   }
   Some(item)
}

unsafe fn row_pressed(
   row: *const u8,
   event: *mut u8,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   const LEFT: u8 = 2;
   const RIGHT: u8 = 3;
   let handled = panic::catch_unwind(|| {
      if phase != modal::PHASE_CAPTURE || !modal::hovered(hit_area, window) {
         return;
      }
      let message = row.addr() as u64;
      let (clicks, button) = unsafe { click(event) };
      match meaning(unsafe { button.read() } == LEFT, clicks, wasm_single_taps()) {
         Meaning::Single { first } => {
            if first {
               wasm_single_tap(&described(message));
            }
            unsafe { modal::stop_propagation(app) };
         },
         Meaning::Double => {
            if let Some(item) = answer(message, window, app) {
               last().menu = Some(Waiting {
                  message,
                  since: Instant::now(),
                  item,
                  window: window.expose_provenance(),
                  app: app.expose_provenance(),
               });
               unsafe { button.write(RIGHT) };
            }
         },
         Meaning::Nothing => {},
      }
   });
   if handled.is_err() {
      log::error!("double click: handling a click failed");
   }
}

pub mod pane {
   use std::{
      collections::HashMap,
      ffi::c_void,
      sync::{
         LazyLock,
         Mutex,
         MutexGuard,
         OnceLock,
         PoisonError,
      },
   };

   use phoenix_hook::x86::read_memory;
   use phoenix_sigs::locate::chat::PaneActions;

   use crate::{
      detour::function_at,
      located::{
         LazyMap,
         PANE_COMMANDS,
      },
   };

   type Handle = [u8; 32];
   type RunFn =
      unsafe extern "C" fn(*const Handle, *const *mut u8, *const u64, *const c_void) -> usize;

   const STACK: usize = 4096;
   const MOST: usize = 4096;

   static COMMANDS: OnceLock<PaneActions> = OnceLock::new();
   static HANDLES: LazyLock<Mutex<HashMap<u64, Handle>>> = LazyLock::new(Mutex::default);

   fn handles() -> MutexGuard<'static, HashMap<u64, Handle>> {
      HANDLES.lock().unwrap_or_else(PoisonError::into_inner)
   }

   pub fn install(ix: &LazyMap<'_>) {
      match PANE_COMMANDS.get(ix) {
         Ok(commands) => {
            COMMANDS.get_or_init(|| commands);
         },
         Err(err) => log::warn!("double click: {err}, replies and edits open the menu"),
      }
   }

   fn handle_in(stack: &[u8], kind: &[u8; 16]) -> Option<Handle> {
      let kind_at = stack.windows(kind.len()).position(|bytes| bytes == kind)?;
      let start = kind_at.checked_sub(16)?;
      stack.get(start..)?.first_chunk().copied()
   }

   pub fn note(message: u64, frames: &[usize]) {
      let Some(commands) = COMMANDS.get().filter(|_| message != 0) else {
         return;
      };
      let mut handles = handles();
      if handles.contains_key(&message) {
         return;
      }
      let mut stacks = frames
         .iter()
         .filter(|&&frame| frame != 0)
         .filter_map(|&frame| read_memory(frame, STACK));
      if let Some(handle) = stacks.find_map(|stack| handle_in(&stack, &commands.pane_kind)) {
         if handles.len() == MOST {
            handles.clear();
         }
         handles.insert(message, handle);
      }
   }

   pub fn run(item: &str, message: u64, window: *const c_void, app: *mut u8) -> bool {
      let command = COMMANDS.get().and_then(|commands| {
         match item {
            "reply" => Some(commands.reply),
            "edit" => Some(commands.edit),
            _ => None,
         }
      });
      let handle = handles().get(&message).copied();
      let (Some(command), Some(handle)) = (command, handle) else {
         return false;
      };
      let run = function_at::<RunFn>(command);
      unsafe {
         run(
            &raw const handle,
            &raw const app,
            &raw const message,
            window,
         )
      };
      true
   }

   #[cfg(test)]
   mod tests {
      use super::*;

      #[test]
      fn the_handle_starts_before_its_kind() {
         let kind = [7_u8; 16];
         let mut stack = [0_u8; 100];
         stack[20] = 1;
         stack[36..52].copy_from_slice(&kind);
         let handle = handle_in(&stack, &kind).expect("there");
         assert_eq!((handle[0], handle[16], handle[31]), (1, 7, 7));
         assert!(handle_in(&stack[30..], &kind).is_none());
         assert!(handle_in(&stack[..50], &kind).is_none());
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn single_clicks_win_over_double_clicks() {
      assert_eq!(meaning(true, 1, true), Meaning::Single { first: true });
      assert_eq!(meaning(true, 2, true), Meaning::Single { first: false });
      assert_eq!(meaning(true, 2, false), Meaning::Double);
      assert_eq!(meaning(true, 1, false), Meaning::Nothing);
      assert_eq!(meaning(true, 3, false), Meaning::Nothing);
      assert_eq!(meaning(false, 2, true), Meaning::Nothing);
   }
}
