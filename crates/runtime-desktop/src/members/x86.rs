use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::OnceLock,
};

use phoenix_hook::{
   image::Image,
   x86::Abi,
};
use phoenix_runtime::lists::SideList;
use phoenix_sigs::locate::{
   Frame,
   rows::{
      self,
      DmRow,
      MemberName,
      MemberRow,
      Recipient,
   },
};

use super::{
   append_to_node,
   append_to_row,
   is_drawn_on,
   rows_cache,
};
use crate::{
   detour::Original,
   host::word_at,
   located::{
      self,
      LazyIndex,
   },
   redraw::{
      self,
      Target,
   },
};

type AddChild = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void;
type AddChildIn =
   unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const u8) -> *mut c_void;
type AddNode = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
type AddNodeIn = unsafe extern "C" fn(*mut c_void, *mut c_void, *const u8) -> *mut c_void;

struct NamePlace {
   closure: Option<usize>,
   user:    usize,
}

static ADD_NAME: Original<AddChild> = Original::new();
static NAME: OnceLock<NamePlace> = OnceLock::new();

pub fn member_names_hooked() -> bool {
   let has_adds = ADD_BUILT.iter().any(Original::is_hooked);
   has_adds || ADD_PLAIN.is_hooked() || ADD_NAME.is_hooked()
}

pub fn dm_names_hooked() -> bool {
   ADD_DM.is_hooked()
}

fn seen_from(image: &Image<'_>, frame: Frame, argument: usize) -> Vec<u8> {
   frame.island(Abi::of(image).arg(argument))
}

pub fn install_member(image: &Image<'static>, row: &MemberRow) {
   const WHAT: &str = "desktop members: member name hook failed";

   let (sites, frame, closure, user) = match &row.name {
      MemberName::Calls {
         sites,
         frame,
         closure_slot,
         env,
      } => (sites, *frame, *closure_slot, *env),
      MemberName::Closure { .. } => {
         log::warn!("desktop members: the member row hooks no name calls, skipping");
         return;
      },
      MemberName::Builder { .. } => return,
   };
   NAME.get_or_init(|| NamePlace { closure, user });
   let island = seen_from(image, frame, 3);
   for &site in sites {
      if unsafe { ADD_NAME.at_call_in(image, site, &island, add_name as AddChildIn, WHAT) } {
         log::info!("desktop members: hooked the member name @ {site:#x}");
      }
   }
}

unsafe extern "C" fn add_name(
   out: *mut c_void,
   div: *mut c_void,
   child: *mut c_void,
   frame: *const u8,
) -> *mut c_void {
   let row = unsafe { ADD_NAME.function()(out, div, child) };
   if !row.is_null()
      && is_drawn_on(SideList::Members)
      && let Some(user) = unsafe { named_in(frame) }
   {
      append_to_row(row, user, SideList::Members);
   }
   row
}

unsafe fn named_in(frame: *const u8) -> Option<u64> {
   let place = NAME.get()?;
   let known = |address: *const u8| (!address.is_null()).then_some(address);
   let follow = |from, offset| {
      let next = unsafe { word_at(from, offset) };
      known(ptr::with_exposed_provenance(next))
   };
   let frame = known(frame)?;
   let captured = match place.closure {
      Some(closure) => follow(frame, closure)?,
      None => frame,
   };
   let user = follow(captured, place.user)?;
   Some(unsafe { word_at(user, 0) } as u64)
}

static ADD_DM: Original<AddChild> = Original::new();
static DM: OnceLock<DmRow> = OnceLock::new();

pub fn install_dm(image: &Image<'static>, row: &DmRow) {
   const WHAT: &str = "desktop members: DM name hook failed";

   let Recipient::Frame(frame) = row.user.held else {
      log::warn!("desktop members: the DM row hooks no name call, skipping the DM list");
      return;
   };
   DM.get_or_init(|| *row);
   if row.window.is_some() {
      redraw::watch(Target::Dms);
   }
   let island = seen_from(image, frame, 3);
   if unsafe { ADD_DM.at_call_in(image, row.call, &island, add_dm as AddChildIn, WHAT) } {
      log::info!("desktop members: hooked the DM name @ {:#x}", row.call);
   }
}

unsafe extern "C" fn add_dm(
   out: *mut c_void,
   div: *mut c_void,
   child: *mut c_void,
   frame: *const u8,
) -> *mut c_void {
   let row = unsafe { ADD_DM.function()(out, div, child) };
   let Some(place) = DM.get().filter(|_| !frame.is_null()) else {
      return row;
   };
   let word = |offset| unsafe { word_at(frame, offset) };
   if let Some(window) = place.window {
      let window = ptr::with_exposed_provenance_mut(word(window));
      unsafe { redraw::capture(Target::Dms, window) };
   }
   if word(place.user.known) != 0 {
      append_to_row(row, word(place.user.id) as u64, SideList::DirectMessages);
   }
   row
}

static ADD_PLAIN: Original<AddNode> = Original::new();
static PLAIN_USER: OnceLock<usize> = OnceLock::new();

pub fn install_plain_rows(image: &Image<'static>, ix: &LazyIndex<'_>, member: &MemberRow) {
   const WHAT: &str = "desktop members: plain member name hook failed";

   if !matches!(member.name, MemberName::Calls { .. }) {
      return;
   }
   let row = match located::get("rows::node_row", || rows::node_row(ix, member.func)) {
      Ok(row) => row,
      Err(err) => {
         log::warn!("desktop members: {err}, skipping plain rows");
         return;
      },
   };
   PLAIN_USER.get_or_init(|| row.id);
   let island = seen_from(image, row.frame, 2);
   if unsafe { ADD_PLAIN.at_call_in(image, row.add, &island, add_plain as AddNodeIn, WHAT) } {
      log::info!(
         "desktop members: hooked the plain member name add @ {:#x}",
         row.add
      );
   }
}

unsafe extern "C" fn add_plain(
   row: *mut c_void,
   name: *mut c_void,
   frame: *const u8,
) -> *mut c_void {
   let row = unsafe { ADD_PLAIN.function()(row, name) };
   match PLAIN_USER.get() {
      Some(&user) if !frame.is_null() => {
         append_to_node(row, unsafe { word_at(frame, user) } as u64)
      },
      _ => row,
   }
}

type BuildName =
   unsafe extern "C" fn(u64, usize, usize, usize, usize, usize, usize, usize) -> *mut c_void;

const ADDS: usize = 4;

static BUILD_NAME: Original<BuildName> = Original::new();
static ADD_BUILT: [Original<AddNode>; ADDS] = [const { Original::new() }; ADDS];

thread_local! {
   static BUILT_FOR: Cell<u64> = const { Cell::new(0) };
}

pub fn install_builder(image: &Image<'static>, row: &MemberRow) {
   const PASSED: usize = 8;
   const WHAT: &str = "desktop members: member name builder hook failed";
   const ADD: &str = "desktop members: member name add hook failed";

   let MemberName::Builder {
      sites,
      stack_args,
      adds,
   } = &row.name
   else {
      return;
   };
   if Abi::of(image).arg_regs().len() + stack_args > PASSED {
      log::warn!(
         "desktop members: the member name builder reads {stack_args} stack arguments, skipping"
      );
      return;
   }
   if adds.len() > ADDS {
      log::warn!("desktop members: {} member name adds, skipping", adds.len());
      return;
   }
   for &site in sites {
      if unsafe { BUILD_NAME.at_call(image, site, build_name, WHAT) } {
         log::info!("desktop members: hooked the member name builder @ {site:#x}");
      }
   }
   let detours: [AddNode; ADDS] = [
      add_built::<0>,
      add_built::<1>,
      add_built::<2>,
      add_built::<3>,
   ];
   for ((&site, detour), original) in adds.iter().zip(detours).zip(&ADD_BUILT) {
      if unsafe { original.at_call(image, site, detour, ADD) } {
         log::info!("desktop members: hooked the member name add @ {site:#x}");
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
) -> *mut c_void {
   BUILT_FOR.set(user);
   rows_cache::adopt_current(user, rows_cache::List::Members);
   unsafe { BUILD_NAME.function()(user, a1, a2, a3, a4, a5, a6, a7) }
}

unsafe extern "C" fn add_built<const ADD: usize>(
   row: *mut c_void,
   parts: *mut c_void,
) -> *mut c_void {
   let row = unsafe { ADD_BUILT[ADD].function()(row, parts) };
   append_to_node(row, BUILT_FOR.take())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_name_is_found_through_the_frame() {
      const USER: u64 = 1 << 50;

      let user = USER;
      let captured = [0, (&raw const user).expose_provenance()];
      let frame = [0, 0, captured.as_ptr().expose_provenance()];
      NAME.get_or_init(|| {
         NamePlace {
            closure: Some(16),
            user:    8,
         }
      });
      let found = |frame: &[usize]| unsafe { named_in(frame.as_ptr().cast()) };
      assert_eq!(found(&frame), Some(USER));
      assert_eq!(found(&[0; 3]), None);
      assert_eq!(unsafe { named_in(ptr::null()) }, None);
      let empty = [0_usize; 2];
      assert_eq!(found(&[0, 0, empty.as_ptr().expose_provenance()]), None);
   }
}
