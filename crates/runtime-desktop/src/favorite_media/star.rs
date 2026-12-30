use phoenix_sigs::{
   layout::ELEMENT_SPACE,
   locate::favorite_media::FavoriteMedia,
};

use super::StarCall;
use crate::{
   detour::function_at,
   gpui::{
      self,
      RawElement,
      gpui_px,
   },
   host::nth_word,
   shape::{
      ABSOLUTE,
      styled,
   },
   switches::Flag,
};

static IS_BROKEN: Flag = Flag::off();

pub unsafe fn star(
   place: *const u8,
   favorite: *const u8,
   id: usize,
   app: usize,
   found: &FavoriteMedia,
) -> Option<RawElement> {
   if IS_BROKEN.is_on() || !gpui::can_dress_on_hover() || !gpui::can_append_any() {
      return None;
   }
   let mut star = RawElement([0; ELEMENT_SPACE]);
   let out = (&raw mut star).cast::<u8>();
   let make = function_at::<StarCall>(found.star.make);
   unsafe {
      make(
         out,
         place.expose_provenance(),
         favorite,
         id,
         found.star.gif,
         1,
         1,
         app,
      );
      if nth_word(out, 0) == 0 {
         return None;
      }
   }
   let mut layer = styled(gpui::bare_box()?, |style| {
      style.set(style.at.position, ABSOLUTE);
      style.lengths(&style.at.inset, gpui_px(0.0));
      style.float(style.at.opacity, 0.0);
   });
   let is_whole = gpui::dress_hover(&mut layer, "velacord-video-star", |style| {
      style.float(style.at.opacity, 1.0);
   }) && gpui::append_any(&mut layer, &mut star);
   if !is_whole {
      IS_BROKEN.turn(true);
      log::warn!("star on videos: no hover look from Discord");
      return None;
   }
   gpui::box_as_any(layer)
}
