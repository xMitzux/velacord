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
      RenderedAccessory,
   },
   detour::guarded,
   gpui,
   headers,
   located::{
      self,
      LazyIndex,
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

pub const MIN_SNOWFLAKE: u64 = 1 << 40;

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   #[cfg(x86_desktop)]
   rows_cache::install(image, ix);
   let member = located::get("rows::member_row", || rows::member_row(ix));
   if let Ok(row) = &member {
      names::install_builder(image, row);
   }
   if !gpui::supports_accessories() {
      log::warn!("desktop members: GPUI text/push primitives unavailable, skipping");
      return;
   }
   gpui::locate_svg(ix);
   let dm = located::DM_ROW.get(ix);
   match member {
      Ok(row) => {
         #[cfg(any(x86_desktop, target_os = "macos"))]
         view::install(image, &row.views);
         #[cfg(x86_desktop)]
         names::install_plain_rows(image, ix, &row);
         names::install_member(image, &row);
      },
      Err(err) => log::warn!("desktop members: {err}, skipping"),
   }
   match dm {
      Ok(row) => names::install_dm(image, &row),
      Err(err) => log::warn!("desktop members: {err}, skipping the DM list"),
   }
}

fn redraw() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   if view::is_watched() {
      redraw::invalidate_or_fallback(&[Target::Members, Target::Dms]);
   } else {
      redraw::invalidate(&[Target::Dms]);
      accessories::invalidate_discord_windows();
   }
   #[cfg(x86_desktop)]
   redraw::kick();
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   accessories::invalidate_discord_windows();
}

fn is_drawn_on(list: SideList) -> bool {
   MEMBERS.active() || lists::marking(list)
}

fn items_of(user: u64, list: SideList) -> Vec<RenderedAccessory> {
   if user < MIN_SNOWFLAKE || !is_drawn_on(list) {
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

fn append_to_node(row: *mut c_void, user: u64) -> *mut c_void {
   const ICON_SIZE: f32 = gpui::icon_px(gpui::NAME_PIECE_PX);

   if row.is_null() {
      return row;
   }
   let items = guarded(|| items_of(user, SideList::Members)).unwrap_or_default();
   headers::append_to_node(row, &items, ICON_SIZE, user)
}

fn append_to_row(row: *mut c_void, user: u64, list: SideList) {
   const DM_LEAD: f32 = 4.0;

   if row.is_null() {
      return;
   }
   guarded(|| {
      let items = items_of(user, list);
      let shown = items
         .iter()
         .filter(|item| !item.text.is_empty() || !item.icons.is_empty());
      let pieces = shown.map(RenderedAccessory::piece).collect::<Vec<_>>();
      let is_dm = list == SideList::DirectMessages;
      if !pieces.is_empty() {
         gpui::append_pieces(row, &pieces, if is_dm { DM_LEAD } else { 0.0 });
      }
   });
}
