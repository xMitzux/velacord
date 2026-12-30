use std::{
   thread,
   time::Duration,
};

use phoenix_hook::image::Image;

use crate::{
   gpui,
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   modal,
   redraw::{
      self,
      Target,
   },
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
      DrawnExtra,
      Side,
      argb_to_rgba,
      mark_item,
      mark_piece,
   },
   known::{
      active,
      known_tint,
      name_parts,
      redecorate,
   },
   row::{
      message_being_drawn,
      set_blurred,
   },
};

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   if !gpui::can_take_extras() {
      log::warn!("rows: text and children can't be added here, nothing is drawn below messages");
      return;
   }
   let Some(row) = located::MESSAGE_ROW
      .get(ix)
      .or_warn("desktop accessories", "skipping")
   else {
      return;
   };
   let render = row.draw;
   if row::install(image, row) {
      body::install(image, ix, render);
   }
}

pub fn redraw_all_windows() {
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
   redraw::redraw_somehow(&[Target::Messages]);
}
