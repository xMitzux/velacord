use phoenix_sigs::{
   layout::ANY_ELEMENT,
   locate::favorite_media::FavoriteMedia,
};

use super::StarFn;
use crate::{
   detour::function_at,
   gpui::{
      self,
      RawAnyElement,
      gpui_px,
   },
   host::word_at,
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
) -> Option<RawAnyElement> {
   if IS_BROKEN.is_on() || !gpui::supports_hover_style() || !gpui::supports_push_any() {
      return None;
   }
   let mut star = RawAnyElement([0; ANY_ELEMENT]);
   let out = (&raw mut star).cast::<u8>();
   let make = function_at::<StarFn>(found.star.make);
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
      if word_at(out, 0) == 0 {
         return None;
      }
   }
   let mut layer = styled(gpui::raw_div()?, |style| {
      style.set(style.at.position, ABSOLUTE);
      style.lengths(&style.at.inset, gpui_px(0.0));
      style.float(style.at.opacity, 0.0);
   });
   let is_whole = gpui::hover_style(&mut layer, "velacord-video-star", |style| {
      style.float(style.at.opacity, 1.0);
   }) && gpui::push_any(&mut layer, &mut star);
   if !is_whole {
      IS_BROKEN.turn(true);
      log::warn!("favorite video: no native hover style");
      return None;
   }
   gpui::div_any(layer)
}
