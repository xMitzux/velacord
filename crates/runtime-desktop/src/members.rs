use std::ffi::c_void;

use phoenix_hook::image::Image;
use phoenix_runtime::lists::{
   self,
   SideList,
};
use phoenix_sigs::locate::rows;

#[cfg(arm64_desktop)] use self::arm64 as names;
#[cfg(x86_desktop)] use self::x86 as names;
#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::redraw::{
   self,
   Target,
};
use crate::{
   accessories::{
      self,
      DrawnExtra,
   },
   detour::guarded,
   gpui,
   headers,
   located::{
      self,
      LazyMap,
   },
};

#[cfg(arm64_desktop)] mod arm64;
mod decorations;
mod fit;
#[cfg(x86_desktop)] pub mod rows_cache;
#[cfg(any(x86_desktop, target_os = "macos"))] mod view;
#[cfg(x86_desktop)] mod x86;

pub use self::{
   decorations::{
      CHANNELS,
      HEADERS,
      MEMBERS,
      Place,
   },
   names::{
      dm_names_hooked,
      member_names_hooked,
   },
};

pub const OLDEST_ID: u64 = 1 << 40;

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   #[cfg(x86_desktop)]
   rows_cache::install(image, ix);
   let member = located::get("rows::row_of_member", || rows::row_of_member(ix));
   if let Ok(row) = &member {
      names::hook_builder(image, row);
   }
   if !gpui::can_take_extras() {
      log::warn!("member list: text and children can't be added here, names stay plain");
      return;
   }
   gpui::find_svg_parts(ix);
   let dm = located::DM_ROW.get(ix);
   match member {
      Ok(row) => {
         #[cfg(any(x86_desktop, target_os = "macos"))]
         view::install(image, &row.views);
         #[cfg(x86_desktop)]
         names::install_plain_rows(image, ix, &row);
         names::hook_member(image, &row);
      },
      Err(err) => log::warn!("member list: {err}, names stay plain"),
   }
   match dm {
      Ok(row) => names::hook_direct(image, &row),
      Err(err) => log::warn!("member list: {err}, the DM list stays plain"),
   }
}

fn redraw() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   if view::is_watched() {
      redraw::redraw_somehow(&[Target::Members, Target::Dms]);
   } else {
      redraw::invalidate(&[Target::Dms]);
      accessories::redraw_all_windows();
   }
   #[cfg(x86_desktop)]
   redraw::kick();
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   accessories::redraw_all_windows();
}

fn is_drawn_on(list: SideList) -> bool {
   MEMBERS.active() || lists::marking(list)
}

fn items_of(user: u64, list: SideList) -> Vec<DrawnExtra> {
   if user < OLDEST_ID || !is_drawn_on(list) {
      return Vec::new();
   }
   let decorated = MEMBERS.active().then(|| MEMBERS.lookup(user));
   let mut items = decorated.flatten().unwrap_or_default();
   let marks = lists::marks(list, user);
   let marks = marks.iter().flat_map(|marks| marks.iter());
   items.extend(marks.map(accessories::mark_item));
   fit::fit(&mut items);
   items
}

fn attach_to_node(row: *mut c_void, user: u64) -> *mut c_void {
   const ICON_SIZE: f32 = gpui::icon_px(gpui::PIECE_HEIGHT);

   if row.is_null() {
      return row;
   }
   let items = guarded(|| items_of(user, SideList::Members)).unwrap_or_default();
   headers::attach_to_node(row, &items, ICON_SIZE, user)
}

fn append_to_row(row: *mut c_void, user: u64, list: SideList) {
   const DM_START: f32 = 4.0;

   if row.is_null() {
      return;
   }
   guarded(|| {
      let items = items_of(user, list);
      let shown = items
         .iter()
         .filter(|item| !item.text.is_empty() || !item.icons.is_empty());
      let pieces = shown.map(DrawnExtra::piece).collect::<Vec<_>>();
      let is_dm = list == SideList::DirectMessages;
      if !pieces.is_empty() {
         gpui::attach_parts(row, &pieces, if is_dm { DM_START } else { 0.0 });
      }
   });
}
