use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::OnceLock,
};

use phoenix_hook::{
   arm64::{
      Insn,
      decode,
   },
   image::Image,
};
use phoenix_runtime::lists::SideList;
use phoenix_sigs::locate::rows::{
   DmRow,
   NameSpot,
   PersonRow,
   Recipient,
};

use super::{
   append_to_node,
   append_to_row,
   is_drawn_on,
};
use crate::{
   detour::Original,
   host::word_at,
};

type AddChild = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void;
type AddChildFrom =
   unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, usize) -> *mut c_void;
type AddNode = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;

const CALL_BYTES: usize = 4;

static DRAW_NAME: Original<AddChild> = Original::new();
static NAME_USER: OnceLock<usize> = OnceLock::new();

pub fn member_names_hooked() -> bool {
   DRAW_NAME.is_hooked() || ADD_BUILT.iter().any(Original::is_hooked)
}

pub fn dm_names_hooked() -> bool {
   DRAW_DM.is_hooked()
}

pub fn install_member(image: &Image<'static>, row: &PersonRow) {
   const WHAT: &str = "desktop members: member name hook failed";

   let NameSpot::Closure { closure, env } = row.name else {
      return;
   };
   NAME_USER.get_or_init(|| env);
   if unsafe { DRAW_NAME.at_builder(image, closure, draw_name, WHAT) } {
      log::info!("desktop members: hooked member name closure @ {closure:#x} (env +{env:#x})");
   }
}

unsafe extern "C" fn draw_name(
   out: *mut c_void,
   row: *mut c_void,
   captured: *mut c_void,
) -> *mut c_void {
   let row = unsafe { DRAW_NAME.function()(out, row, captured) };
   if row.is_null() || captured.is_null() || !is_drawn_on(SideList::Members) {
      return row;
   }
   if let Some(&user) = NAME_USER.get() {
      let user = unsafe { word_at(captured.cast(), user) };
      let user = ptr::with_exposed_provenance::<u64>(user);
      if !user.is_null() {
         append_to_row(row, unsafe { user.read_unaligned() }, SideList::Members);
      }
   }
   row
}

type DrawDm = unsafe extern "C" fn(
   *mut c_void,
   *mut c_void,
   *const u8,
   *mut c_void,
   *mut c_void,
) -> *mut c_void;

static DRAW_DM: Original<DrawDm> = Original::new();
static ADD_CHILD: Original<AddChild> = Original::new();
static DM: OnceLock<DmRow> = OnceLock::new();

thread_local! {
   static DM_WITH: Cell<Option<u64>> = const { Cell::new(None) };
   static BUILT_FOR: Cell<u64> = const { Cell::new(0) };
}

pub fn install_dm(image: &Image<'static>, row: &DmRow) {
   const RETURN: u32 = 3;
   const ROW: &str = "desktop members: DM row hook failed";
   const CHILD: &str = "desktop members: DM child hook failed";

   let Recipient::Props { child: inner } = row.user.held else {
      return;
   };
   DM.get_or_init(|| *row);
   let is_hooked = unsafe {
      DRAW_DM.at_builder(image, row.draw, draw_dm, ROW)
         && ADD_CHILD.at_builder_in(image, inner, RETURN, add_child as AddChildFrom, CHILD)
   };
   if is_hooked {
      log::info!(
         "desktop members: hooked DM row @ {:#x} (name @ {:#x}, child {inner:#x})",
         row.draw,
         row.call
      );
   }
}

unsafe extern "C" fn draw_dm(
   out: *mut c_void,
   view: *mut c_void,
   props: *const u8,
   window: *mut c_void,
   context: *mut c_void,
) -> *mut c_void {
   #[cfg(target_os = "macos")]
   if !context.is_null() && crate::redraw::available() {
      unsafe {
         crate::redraw::observe_app(context.cast::<*mut c_void>().read());
         crate::redraw::capture(crate::redraw::Target::Dms, window);
      }
   }
   let place = DM.get().filter(|_| !props.is_null());
   let with = place.and_then(|place| unsafe {
      (word_at(props, place.user.known) != 0).then(|| word_at(props, place.user.id) as u64)
   });
   let outer = DM_WITH.replace(with);
   let row = unsafe { DRAW_DM.function()(out, view, props, window, context) };
   DM_WITH.set(outer);
   row
}

unsafe extern "C" fn add_child(
   out: *mut c_void,
   div: *mut c_void,
   inner: *mut c_void,
   from: usize,
) -> *mut c_void {
   let row = unsafe { ADD_CHILD.function()(out, div, inner) };
   let is_name = DM.get().is_some_and(|dm| dm.call + CALL_BYTES == from);
   if is_name && let Some(user) = DM_WITH.get() {
      append_to_row(row, user, SideList::DirectMessages);
   }
   row
}

type BuildName = unsafe extern "C" fn(
   u64,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   f64,
   f64,
   f64,
   f64,
   f64,
   f64,
   f64,
   f64,
) -> *mut c_void;

const ADDS: usize = 4;

static BUILD_NAME: Original<BuildName> = Original::new();
static ADD_BUILT: [Original<AddNode>; ADDS] = [const { Original::new() }; ADDS];

fn called_at(image: &Image<'_>, call: usize) -> Option<usize> {
   let word = image.read(call, CALL_BYTES)?.first_chunk()?;
   match decode(u32::from_le_bytes(*word), call) {
      Insn::Bl { target } => Some(target),
      _ => None,
   }
}

pub fn install_builder(image: &Image<'static>, row: &PersonRow) {
   const WHAT: &str = "desktop members: member name builder hook failed";
   const ADD: &str = "desktop members: member name add hook failed";

   let NameSpot::Builder {
      stack_args, adds, ..
   } = &row.name
   else {
      return;
   };
   if *stack_args > 0 {
      log::warn!(
         "desktop members: the member name builder reads {stack_args} stack arguments, skipping"
      );
      return;
   }
   let added = adds.iter().filter_map(|&add| called_at(image, add));
   let mut added = added.collect::<Vec<_>>();
   added.sort_unstable();
   added.dedup();
   if !(1..=ADDS).contains(&added.len()) {
      log::warn!(
         "desktop members: {} member name add targets, skipping",
         added.len()
      );
      return;
   }
   if !unsafe { BUILD_NAME.at_entry(image, row.func, build_name, WHAT) } {
      return;
   }
   log::info!(
      "desktop members: hooked the member name builder @ {:#x}",
      row.func
   );
   let detours: [AddNode; ADDS] = [
      add_built::<0>,
      add_built::<1>,
      add_built::<2>,
      add_built::<3>,
   ];
   for ((add, detour), original) in added.into_iter().zip(detours).zip(&ADD_BUILT) {
      if unsafe { original.at_entry(image, add, detour, ADD) } {
         log::info!("desktop members: hooked the member name add @ {add:#x}");
      }
   }
}

unsafe extern "C" fn build_name(
   user: u64,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   f0: f64,
   f1: f64,
   f2: f64,
   f3: f64,
   f4: f64,
   f5: f64,
   f6: f64,
   f7: f64,
) -> *mut c_void {
   BUILT_FOR.set(user);
   unsafe {
      BUILD_NAME.function()(
         user, a1, a2, a3, a4, a5, a6, a7, f0, f1, f2, f3, f4, f5, f6, f7,
      )
   }
}

unsafe extern "C" fn add_built<const ADD: usize>(
   row: *mut c_void,
   parts: *mut c_void,
) -> *mut c_void {
   let row = unsafe { ADD_BUILT[ADD].function()(row, parts) };
   append_to_node(row, BUILT_FOR.take())
}
