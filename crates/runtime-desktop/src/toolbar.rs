use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::{
      Arc,
      LazyLock,
      Mutex,
      OnceLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   layout::SCRATCH_BYTES,
   locate::channel::{
      self,
      ToolbarOfChannel,
   },
};

use crate::{
   accessories,
   detour::{
      Original,
      guarded,
   },
   gpui::{
      self,
      ClosureTable,
      Scratch,
      TextRef,
   },
   host::nth_word,
   located::{
      self,
      LazyMap,
   },
   presses::Presses,
   switches::{
      Flag,
      locked,
   },
};

type ButtonCall = unsafe extern "C" fn(
   made: *mut u8,
   id: *const u8,
   id_length: usize,
   icon: u32,
   tooltip: *mut TextRef,
   is_selected: u8,
   app: *mut c_void,
) -> *mut u8;
type FlagButtonCall = unsafe extern "C" fn(
   made: *mut u8,
   id: *const u8,
   id_length: usize,
   icon: u32,
   tooltip: *mut TextRef,
   is_selected: u8,
   flag: u8,
   app: *mut c_void,
) -> *mut u8;
type AddCall = unsafe extern "C" fn(longer: *mut u8, bar: *mut u8, button: *mut u8) -> *mut u8;
type Made = Scratch<SCRATCH_BYTES>;

static BUTTON: Original<ButtonCall> = Original::new();
static FLAG_BUTTON: Original<FlagButtonCall> = Original::new();
static ADD: Original<AddCall> = Original::new();
static FOUND: OnceLock<ToolbarOfChannel> = OnceLock::new();
static READY: Flag = Flag::off();
static BUTTONS: LazyLock<Mutex<Arc<Vec<Button>>>> = LazyLock::new(Mutex::default);
static PRESSES: Presses = Presses::new("velacord-header");
static PRESSED: ClosureTable = ClosureTable::for_u64(pressed as *const c_void);

thread_local! {
   static MEMBERS_DRAWN: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Button {
   id:      u64,
   icon:    u16,
   label:   String,
   element: &'static str,
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   const WHAT: &str = "header buttons";

   let found = located::get("channel::toolbar_of_channel", || {
      channel::toolbar_of_channel(ix)
   });
   let found = match found {
      Ok(found) => FOUND.get_or_init(|| found),
      Err(err) => return log::warn!("{WHAT}: {err}, so there are none"),
   };
   let logged = |is_hooked: bool, place: usize| {
      if is_hooked {
         log::info!("{WHAT}: hooked @ {place:#x}");
      }
      is_hooked
   };
   let has_button = unsafe {
      if found.button.takes_flag {
         FLAG_BUTTON.at_builder(image, found.button.make, flag_button, WHAT)
      } else {
         BUTTON.at_builder(image, found.button.make, button, WHAT)
      }
   };
   let is_ready = logged(has_button, found.button.make)
      && logged(
         unsafe { ADD.at_builder(image, found.add, added, WHAT) },
         found.add,
      );
   READY.turn(is_ready);
}

pub fn ready() -> bool {
   READY.is_on()
}

pub fn set(id: u64, icon: u16, label: String) {
   let new = Button {
      id,
      icon,
      label,
      element: gpui::intern_str(&format!("velacord-header-{id}")),
   };
   if put(&mut locked(&BUTTONS), new) {
      accessories::redraw_all_windows();
   }
}

fn put(buttons: &mut Arc<Vec<Button>>, new: Button) -> bool {
   let known = buttons.iter().position(|button| button.id == new.id);
   if known.is_some_and(|known| buttons[known] == new) {
      return false;
   }
   let buttons = Arc::make_mut(buttons);
   match known {
      Some(known) => buttons[known] = new,
      None => buttons.push(new),
   }
   true
}

pub fn remove(id: u64) {
   Arc::make_mut(&mut locked(&BUTTONS)).retain(|button| button.id != id);
   accessories::redraw_all_windows();
}

fn saw(id: *const u8, app: *mut c_void) {
   if FOUND.wait().members == id.addr() {
      MEMBERS_DRAWN.set(app);
   }
}

unsafe extern "C" fn button(
   made: *mut u8,
   id: *const u8,
   id_length: usize,
   icon: u32,
   tooltip: *mut TextRef,
   is_selected: u8,
   app: *mut c_void,
) -> *mut u8 {
   saw(id, app);
   unsafe { BUTTON.function()(made, id, id_length, icon, tooltip, is_selected, app) }
}

unsafe extern "C" fn flag_button(
   made: *mut u8,
   id: *const u8,
   id_length: usize,
   icon: u32,
   tooltip: *mut TextRef,
   is_selected: u8,
   flag: u8,
   app: *mut c_void,
) -> *mut u8 {
   saw(id, app);
   unsafe { FLAG_BUTTON.function()(made, id, id_length, icon, tooltip, is_selected, flag, app) }
}

unsafe extern "C" fn added(longer: *mut u8, bar: *mut u8, button: *mut u8) -> *mut u8 {
   let bar = unsafe { ADD.function()(longer, bar, button) };
   let app = MEMBERS_DRAWN.replace(ptr::null_mut());
   if !app.is_null() && !bar.is_null() && ready() {
      let buttons = Arc::clone(&locked(&BUTTONS));
      for button in buttons.iter() {
         guarded(|| unsafe { add(bar, button, app) });
      }
   }
   bar
}

unsafe fn made(button: &Button, app: *mut c_void) -> Option<Made> {
   let mut made = Made::zeroed();
   let place = made.as_mut_ptr();
   let (id, id_length) = (button.element.as_ptr(), button.element.len());
   let icon = u32::from(button.icon);
   let mut tooltip = TextRef::from_str(&button.label);
   let tooltip = &raw mut tooltip;
   if let Some(build) = FLAG_BUTTON.known() {
      unsafe { build(place, id, id_length, icon, tooltip, 0, 0, app) };
   } else {
      let build = BUTTON.known()?;
      unsafe { build(place, id, id_length, icon, tooltip, 0, app) };
   }
   Some(made)
}

unsafe fn add(bar: *mut u8, button: &Button, app: *mut c_void) {
   let found = FOUND.wait();
   let Some(mut made) = (unsafe { made(button, app) }) else {
      return;
   };
   if unsafe { nth_word(made.as_ptr(), found.button.click) } == 0
      && let Some(id) = gpui::new_rc_number(button.id)
   {
      let listener = [
         id.expose_provenance(),
         (&raw const PRESSED).expose_provenance(),
      ];
      made.put(found.button.click, listener);
   }
   let mut longer = Made::zeroed();
   unsafe {
      ADD.function()(longer.as_mut_ptr(), bar, made.as_mut_ptr());
      ptr::copy_nonoverlapping(longer.as_ptr(), bar, found.bytes);
   }
}

unsafe extern "C" fn pressed(id: *const u64, _: *const c_void, _: *mut c_void, _: *mut c_void) {
   if let Some(&id) = unsafe { id.as_ref() } {
      PRESSES.send(id);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn button(id: u64, label: &str) -> Button {
      Button {
         id,
         icon: 7,
         label: label.to_owned(),
         element: "velacord-header",
      }
   }

   #[test]
   fn a_button_keeps_its_place_when_it_changes() {
      let mut buttons = Arc::new(Vec::new());
      assert!(put(&mut buttons, button(1, "one")));
      assert!(put(&mut buttons, button(2, "two")));
      let drawn = Arc::clone(&buttons);

      assert!(!put(&mut buttons, button(1, "one")));
      assert!(Arc::ptr_eq(&drawn, &buttons));
      assert!(put(&mut buttons, button(1, "first")));
      assert_eq!(*buttons, [button(1, "first"), button(2, "two")]);
      assert_eq!(*drawn, [button(1, "one"), button(2, "two")]);
   }
}
