use crate::mana_theme::{
   color_to_hsla,
   velacord_palette,
};

pub(super) const CONTENT_WIDTH: f32 = 920.0;

#[derive(Clone, Copy)]
pub(super) struct Theme {
   pub(super) text:     [f32; 4],
   pub(super) muted:    [f32; 4],
   pub(super) accent:   [f32; 4],
   pub(super) danger:   [f32; 4],
   pub(super) positive: [f32; 4],
   pub(super) border:   [f32; 4],
   pub(super) code:     [f32; 4],
}

impl Theme {
   pub(super) fn live() -> Self {
      let pal = velacord_palette();
      Self {
         text:     color_to_hsla(pal.text, None),
         muted:    color_to_hsla(pal.text_muted, None),
         accent:   color_to_hsla(pal.accent, None),
         danger:   color_to_hsla(pal.danger, None),
         positive: color_to_hsla(pal.positive, None),
         border:   color_to_hsla(pal.border, None),
         code:     color_to_hsla(pal.bg_code, None),
      }
   }

   #[must_use]
   pub(super) const fn alpha(color: [f32; 4], alpha: f32) -> [f32; 4] {
      [color[0], color[1], color[2], alpha]
   }
}
