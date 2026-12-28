use std::{
   thread,
   time::Duration,
};

use phoenix_hook::image::Image;

#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::redraw::{
   self,
   Target,
};
use crate::{
   gpui,
   located::{
      self,
      LazyIndex,
   },
   modal,
   soon::Soon,
};

mod body;
mod deleted;
mod item;
mod known;
mod row;

#[cfg(x86_desktop)] pub use known::lines_above;

pub use self::{
   deleted::install as install_optimistic_delete,
   item::{
      RenderedAccessory,
      Side,
      argb_to_rgba,
      mark_item,
      mark_piece,
   },
   known::{
      active,
      cached_tint,
      header_items,
      redecorate,
   },
   row::{
      current_rendering_message_id,
      set_blurred,
   },
};

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   if !gpui::supports_accessories() {
      log::warn!("desktop accessories: GPUI text/push primitives unavailable, skipping");
      return;
   }
   let row = match located::MESSAGE_ROW.get(ix) {
      Ok(row) => row,
      Err(err) => {
         log::warn!("desktop accessories: {err}, skipping");
         return;
      },
   };
   let render = row.draw;
   if row::install(image, row) {
      body::install(image, ix, render);
   }
}

pub fn invalidate_discord_windows() {
   const GAP: Duration = Duration::from_millis(100);
   static SOON: Soon = Soon::new("velacord-redraw", || {
      modal::force_redraw();
      thread::sleep(GAP);
   });

   if !SOON.ask() {
      modal::force_redraw();
   }
}

pub fn redraw() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   redraw::invalidate_or_fallback(&[Target::Messages]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   invalidate_discord_windows();
}
