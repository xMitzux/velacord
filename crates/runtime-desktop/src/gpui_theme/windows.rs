use phoenix_runtime::Surfaces;

use crate::{
   gpui::argb_to_hsla,
   gpui_theme::geometry::{
      QUAD_SIZE,
      read4,
      write4,
   },
};

const RGB: u32 = 0x00FF_FFFF;
const FAINT: u32 = 0x0100_0000;
const SOLID: u32 = 0xFF00_0000;
const NEARLY_SOLID: u32 = 0xFE00_0000;
const BOUNDS: usize = 8;
const MASK: usize = 24;
const KIND: usize = 40;
const COLOR: usize = 48;
const SAME: f32 = 0.002;
const TITLE_BAR: f32 = 0.1;
const STAGE: [f32; 2] = [0.4, 0.25];

pub fn card_mark(profile: u32) -> u32 {
   profile & RGB | NEARLY_SOLID
}

pub(super) fn fill(quads: &mut [u8], surfaces: &Surfaces, save: &mut impl FnMut(usize, [f32; 4])) {
   let faint = argb_to_hsla(surfaces.windows & RGB | FAINT);
   let frame = argb_to_hsla(surfaces.frame);
   let panel = argb_to_hsla(surfaces.panel);
   let menus = argb_to_hsla(surfaces.menus | SOLID);
   let windows = argb_to_hsla(surfaces.windows | SOLID);
   let profile = argb_to_hsla(surfaces.profile | SOLID);
   let call = argb_to_hsla(surfaces.call | SOLID);
   let size = quads
      .chunks_exact(QUAD_SIZE)
      .map(|quad| read4(quad, MASK))
      .fold([0.0_f32; 2], |[wide, tall], [x, y, w, h]| [wide.max(x + w), tall.max(y + h)]);
   let mark = argb_to_hsla(card_mark(surfaces.profile));
   let mut in_window = false;
   let mut card = None;
   for (index, quad) in quads.chunks_exact_mut(QUAD_SIZE).enumerate() {
      if quad[KIND..KIND + 4] != [0; 4] {
         continue;
      }
      let color = read4(quad, COLOR);
      let bounds = read4(quad, BOUNDS);
      let inside = card.is_some_and(|card| holds(card, bounds));
      let [hue, saturation, lightness, alpha] = if inside && same(color, menus) {
         profile
      } else if is_stage(bounds, color, size) {
         call
      } else if in_window && is_faint(color, faint) {
         let [hue, saturation, lightness, _] = windows;
         [hue, saturation, lightness, (color[3] / faint[3]).min(1.0)]
      } else if in_window && same(color, panel) {
         windows
      } else {
         if same(color, mark) {
            card = Some(bounds);
         }
         in_window = in_window || dims(bounds, color, size) && !same(color, frame);
         continue;
      };
      save(index * QUAD_SIZE + COLOR, color);
      write4(quad, COLOR, [hue, saturation, lightness, alpha]);
   }
}

fn holds(outer: [f32; 4], inner: [f32; 4]) -> bool {
   inner[0] >= outer[0] - 1.0
      && inner[1] >= outer[1] - 1.0
      && inner[0] + inner[2] <= outer[0] + outer[2] + 1.0
      && inner[1] + inner[3] <= outer[1] + outer[3] + 1.0
}

fn is_stage([_, _, w, h]: [f32; 4], [_, saturation, lightness, alpha]: [f32; 4], [wide, tall]: [f32; 2]) -> bool {
   saturation == 0.0 && lightness == 0.0 && alpha >= 1.0 && w >= wide * STAGE[0] && h >= tall * STAGE[1]
}

fn is_faint([hue, saturation, lightness, alpha]: [f32; 4], faint: [f32; 4]) -> bool {
   alpha > 0.0 && alpha <= faint[3] + SAME && same([hue, saturation, lightness, faint[3]], faint)
}

fn dims([x, y, w, h]: [f32; 4], [_, _, _, alpha]: [f32; 4], [wide, tall]: [f32; 2]) -> bool {
   alpha > 0.05
      && alpha < 0.99
      && x <= 1.0
      && y <= tall * TITLE_BAR
      && x + w >= wide - 1.0
      && y + h >= tall - 1.0
}

fn same(left: [f32; 4], right: [f32; 4]) -> bool {
   left.iter().zip(right).all(|(left, right)| (left - right).abs() <= SAME)
}

#[cfg(test)]
mod tests {
   use super::*;

   const LOOK: Surfaces = Surfaces {
      gap:      0.0,
      round:    0.0,
      frame:    0x4D00_0000,
      servers:  0,
      channels: 0,
      chat:     0,
      members:  0,
      panel:    0xB310_2030,
      menus:    0xFF0A_4A20,
      windows:  0xFF10_306A,
      profile:  0xFF6A_3000,
      call:     0xFF50_0050,
   };
   const WHOLE: [f32; 4] = [0.0, 0.0, 1000.0, 800.0];
   const INSIDE: [f32; 4] = [60.0, 60.0, 50.0, 20.0];

   fn quad(bounds: [f32; 4], color: [f32; 4]) -> [u8; QUAD_SIZE] {
      let mut quad = [0; QUAD_SIZE];
      write4(&mut quad, BOUNDS, bounds);
      write4(&mut quad, MASK, WHOLE);
      write4(&mut quad, COLOR, color);
      quad
   }

   fn filled(quads: &[[u8; QUAD_SIZE]]) -> Vec<[f32; 4]> {
      let mut all = quads.concat();
      let before = all.clone();
      let mut saved = Vec::new();
      fill(&mut all, &LOOK, &mut |at, color| saved.push((at, color)));
      let colors = all.chunks_exact(QUAD_SIZE).map(|quad| read4(quad, COLOR)).collect();
      for (at, color) in saved {
         write4(&mut all, at, color);
      }
      assert_eq!(all, before);
      colors
   }

   #[test]
   fn only_what_lies_over_the_dimmed_app_gets_solid() {
      let faint = argb_to_hsla(LOOK.windows & RGB | FAINT);
      let panel = argb_to_hsla(LOOK.panel);
      let dim = [0.0, 0.0, 0.0, 0.8];
      let colors = filled(&[
         quad(WHOLE, argb_to_hsla(LOOK.frame)),
         quad([300.0, 32.0, 700.0, 768.0], faint),
         quad(INSIDE, panel),
         quad([0.0, 32.0, 1000.0, 768.0], dim),
         quad([49.0, 41.0, 250.0, 700.0], faint),
         quad(INSIDE, panel),
         quad(INSIDE, [0.1, 0.5, 0.5, 1.0]),
      ]);
      let windows = argb_to_hsla(LOOK.windows);
      let expected = [argb_to_hsla(LOOK.frame), faint, panel, dim, windows, windows, [0.1, 0.5, 0.5, 1.0]];
      assert!(colors.iter().zip(expected).all(|(color, expected)| same(*color, expected)), "{colors:?}");
   }

   #[test]
   fn only_the_large_black_area_of_a_call_gets_the_call_color() {
      let black = [0.0, 0.0, 0.0, 1.0];
      let own = argb_to_hsla(0xFF00_0001);
      let colors = filled(&[
         quad(WHOLE, own),
         quad([300.0, 32.0, 700.0, 768.0], black),
         quad(INSIDE, black),
      ]);
      let expected = [own, argb_to_hsla(LOOK.call), black];
      assert!(colors.iter().zip(expected).all(|(color, expected)| same(*color, expected)), "{colors:?}");
   }

   #[test]
   fn menu_color_turns_into_profile_color_only_inside_the_card() {
      let menus = argb_to_hsla(LOOK.menus);
      let profile = argb_to_hsla(LOOK.profile);
      let mark = argb_to_hsla(card_mark(LOOK.profile));
      let colors = filled(&[
         quad(INSIDE, menus),
         quad([50.0, 50.0, 300.0, 400.0], mark),
         quad([51.0, 51.0, 298.0, 398.0], menus),
         quad(INSIDE, profile),
         quad([100.0, 300.0, 50.0, 50.0], menus),
         quad([100.0, 300.0, 400.0, 50.0], menus),
      ]);
      let expected = [menus, mark, profile, profile, profile, menus];
      assert!(colors.iter().zip(expected).all(|(color, expected)| same(*color, expected)), "{colors:?}");
   }
}
