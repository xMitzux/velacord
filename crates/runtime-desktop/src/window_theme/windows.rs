use phoenix_runtime::Surfaces;

use crate::{
   gpui::argb_as_hsla,
   window_theme::geometry::{
      QUAD_BYTES,
      read4,
      size_of_scene,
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
pub(super) const COLOR: usize = 48;
const FADE: [usize; 2] = [68, 88];
const FADING: u32 = 1;
pub(super) const BORDER: usize = 112;
const BRAND: u32 = 0xFF58_65F2;
const LEAST_ALPHA: u32 = 1 << 24;
const SAME: f32 = 0.002;
const TITLE_BAR: f32 = 0.1;
const STAGE: [f32; 2] = [0.4, 0.15];
const POPUP: [f32; 2] = [200.0, 150.0];
const POPUP_INSET: [f32; 2] = [0.5, 8.0];
const POPUP_BUTTON: f32 = 0.35;
const NEUTRAL: [f32; 2] = [0.15, 0.3];
const MOST_OF: [f32; 2] = [0.6, 0.3];
const HOVER: [f32; 2] = [0.35, 0.8];
const SHADOW_SHIFT: f32 = 6.0;
const BACKING: f32 = 254.0 / 255.0;

pub fn card_mark(profile: u32) -> u32 {
   profile & RGB | NEARLY_SOLID
}

pub fn page_mark(chat: u32) -> u32 {
   chat - u32::from(chat >> 24 > 1) * LEAST_ALPHA
}

#[derive(Clone, Copy, Default)]
struct Backgrounds {
   pages: [u32; 3],
   cards: [u32; 2],
   board: u32,
}

pub(super) fn solid<const N: usize>(colors: [u32; N]) -> [Option<[f32; 4]>; N] {
   colors.map(|color| (color >= SOLID).then(|| argb_as_hsla(color)))
}

pub(super) fn one_of(colors: &[Option<[f32; 4]>], color: [f32; 4]) -> bool {
   colors.iter().flatten().any(|known| same(color, *known))
}

fn fade(
   quad: &mut [u8],
   start: usize,
   pages: &[Option<[f32; 4]>],
   own: [f32; 4],
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   for at in FADE {
      let color = read4(quad, at);
      if one_of(pages, [color[0], color[1], color[2], 1.0]) {
         save(start + at, color);
         write4(quad, at, [own[0], own[1], own[2], color[3] * own[3]]);
      }
   }
}

fn follow_call(
   quad: &mut [u8],
   start: usize,
   call: [f32; 4],
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   for at in FADE {
      let color = read4(quad, at);
      save(start + at, color);
      write4(quad, at, [call[0], call[1], call[2], color[3] * call[3]]);
   }
}

pub(super) fn fill(
   quads: &mut [u8],
   surfaces: &Surfaces,
   shadows: impl FnOnce() -> Vec<[f32; 4]>,
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   let backgrounds = Backgrounds {
      pages: crate::mana_theme::page_colors(),
      cards: crate::mana_theme::card_colors(),
      board: crate::mana_theme::soundboard_color(),
   };
   let shadows = if board_paint(surfaces.call, backgrounds.board).is_some() {
      shadows()
   } else {
      Vec::new()
   };
   recolor(quads, surfaces, backgrounds, &shadows, save);
}

fn recolor(
   quads: &mut [u8],
   surfaces: &Surfaces,
   backgrounds: Backgrounds,
   shadows: &[[f32; 4]],
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   let pages = solid(if surfaces.windows == 0 {
      [0; 3]
   } else {
      backgrounds.pages
   });
   let cards = solid(if surfaces.profile == 0 {
      [0; 2]
   } else {
      backgrounds.cards
   });
   let faint = argb_as_hsla(surfaces.windows & RGB | FAINT);
   let frame = argb_as_hsla(surfaces.frame);
   let panel = argb_as_hsla(surfaces.panel);
   let menus = argb_as_hsla(surfaces.menus | SOLID);
   let windows = argb_as_hsla(surfaces.windows | SOLID);
   let profile = argb_as_hsla(surfaces.profile | SOLID);
   let call = own_paint(surfaces.call);
   let board = board_paint(surfaces.call, backgrounds.board);
   let size = size_of_scene(quads);
   let mark = argb_as_hsla(card_mark(surfaces.profile));
   let page = argb_as_hsla(card_mark(surfaces.chat));
   let mut in_window = false;
   let mut card = None;
   let panel_pages = solid(backgrounds.pages);
   let [_, _, panel_gray] = panel_pages;
   let mut popup: Option<([f32; 4], [f32; 4])> = None;
   let mut middle = [0.0; 4];
   let mut covered: Option<[f32; 4]> = None;
   let mut stage: Option<[f32; 4]> = None;
   let own = [
      surfaces.servers,
      surfaces.channels,
      surfaces.chat,
      page_mark(surfaces.chat),
      surfaces.members,
   ]
   .map(|color| (color >> 24 > 0).then(|| argb_as_hsla(color)));
   let mut painted: Vec<([f32; 4], [f32; 4])> = Vec::new();
   let shaded = quads.chunks_exact(QUAD_BYTES).rposition(|quad| {
      quad[KIND..KIND + 4] == FADING.to_ne_bytes()
         && read4(quad, BOUNDS)[2] >= size[0] * STAGE[0]
         && is_shade(quad)
   });
   for (index, quad) in quads.chunks_exact_mut(QUAD_BYTES).enumerate() {
      if quad[KIND..KIND + 4] != [0; 4] {
         if quad[KIND..KIND + 4] != FADING.to_ne_bytes() {
            continue;
         }
         if surfaces.call != 0
            && stage.is_some_and(|stage| spans(stage, read4(quad, BOUNDS)))
            && is_shade(quad)
         {
            follow_call(quad, index * QUAD_BYTES, call, save);
         } else if in_window && surfaces.panel == 0 {
            fade(quad, index * QUAD_BYTES, &pages, windows, save);
         } else if !in_window
            && let Some((_, color)) = painted
               .iter()
               .rfind(|(area, _)| holds(*area, read4(quad, BOUNDS)))
         {
            fade(quad, index * QUAD_BYTES, &panel_pages, *color, save);
         }
         continue;
      }
      let color = read4(quad, COLOR);
      let bounds = read4(quad, BOUNDS);
      if !in_window && one_of(&own, color) {
         painted.push((bounds, color));
      }
      let inside = card.is_some_and(|card| holds(card, bounds));
      if let Some((outer, _)) = popup
         && over_popup(outer, bounds, shadows)
      {
         popup = None;
         covered = Some(outer);
      }
      let under_cover = covered.is_some_and(|outer| holds(outer, bounds));
      let inset = stage.is_some_and(|stage| is_inset(stage, bounds));
      let tile = inset && shaded.is_some_and(|last| index < last);
      let on_stage = !inset && is_stage(bounds, color, size);
      if on_stage {
         stage.get_or_insert(bounds);
      }
      let [hue, saturation, lightness, alpha] =
         if inside && (surfaces.menus != 0 && same(color, menus) || one_of(&cards, color)) {
            profile
         } else if let Some(board) = board
            && popup.is_some_and(|(outer, fill)| {
               same(color, fill) && holds(outer, bounds) && holds(bounds, outer)
            })
            && apart(middle, read4(quad, MASK))
         {
            board
         } else if let Some(board) = board
            && popup.is_some_and(|(outer, fill)| {
               holds(outer, bounds)
                  && (same(color, fill) || is_black(color) || one_of(&panel_pages, color))
            })
         {
            [board[0], board[1], board[2], 0.0]
         } else if let Some(board) = board
            && popup.is_some_and(|(outer, _)| holds(outer, bounds))
            && is_neutral(color)
         {
            [
               color[0],
               color[1],
               color[2],
               color[3] * (board[3] + POPUP_BUTTON).min(1.0),
            ]
         } else if surfaces.call != 0 && on_stage {
            call
         } else if let Some(board) = board
            && !under_cover
            && !on_stage
            && !tile
            && is_side_window(bounds, read4(quad, MASK), color, panel_gray)
         {
            popup = Some((bounds, color));
            middle = read4(quad, MASK);
            board
         } else if in_window && surfaces.windows != 0 && is_faint(color, faint) {
            let [hue, saturation, lightness, _] = windows;
            [hue, saturation, lightness, (color[3] / faint[3]).min(1.0)]
         } else if in_window && surfaces.windows != 0 && surfaces.chat != 0 && same(color, page) {
            windows
         } else if in_window && surfaces.windows != 0 && surfaces.panel != 0 && same(color, panel) {
            windows
         } else if in_window && one_of(&pages, color) {
            windows
         } else {
            if surfaces.profile != 0 && same(color, mark) {
               card = Some(bounds);
            }
            in_window = in_window || dims(bounds, color, size) && !same(color, frame);
            continue;
         };
      save(index * QUAD_BYTES + COLOR, color);
      write4(quad, COLOR, [hue, saturation, lightness, alpha]);
   }
}

pub(super) fn scale_of(quads: &[u8], window: f32) -> Option<f32> {
   let [wide, _] = size_of_scene(quads);
   let scale = wide / window;
   (window >= 1.0 && (0.5..=6.0).contains(&scale)).then_some(scale)
}

pub(super) fn tint(
   quads: &mut [u8],
   accent: Option<u32>,
   areas: &[([f32; 4], u32)],
   window: f32,
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   let [wide, _] = size_of_scene(quads);
   let scale = wide / window.max(1.0);
   let brand = argb_as_hsla(BRAND);
   let accent = accent.map(argb_as_hsla);
   for (index, quad) in quads.chunks_exact_mut(QUAD_BYTES).enumerate() {
      let start = index * QUAD_BYTES;
      if let Some([hue, saturation, lightness, _]) = accent {
         for at in [COLOR, BORDER] {
            let color = read4(quad, at);
            if color[3] > 0.0 && same([color[0], color[1], color[2], 1.0], brand) {
               save(start + at, color);
               write4(quad, at, [hue, saturation, lightness, color[3]]);
            }
         }
      }
      let color = read4(quad, COLOR);
      let bounds = seen(read4(quad, BOUNDS), read4(quad, MASK));
      let own = areas
         .iter()
         .find(|(area, _)| covers(area.map(|side| side * scale), bounds));
      if let Some((_, own)) = own
         && (color[3] > 0.0 || quad[KIND..KIND + 4] != [0; 4])
      {
         save(start + KIND, read4(quad, KIND));
         save(start + COLOR, color);
         quad[KIND..KIND + 4].fill(0);
         write4(quad, COLOR, argb_as_hsla(*own));
      }
   }
}

pub(super) fn clear_hovers(
   quads: &mut [u8],
   shadows: impl FnOnce() -> Vec<[f32; 4]>,
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   let [_, _, card] = crate::mana_theme::page_colors();
   let [_, hover] = crate::mana_theme::card_colors();
   if card != 0 && card < SOLID && hover >= SOLID {
      see_through(quads, &shadows(), card, hover, save);
   }
}

fn see_through(
   quads: &mut [u8],
   shadows: &[[f32; 4]],
   card: u32,
   hover: u32,
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   let [hue, saturation, lightness, _] = argb_as_hsla(hover);
   let alpha = (f32::from(card.to_be_bytes()[0]) / 255.0 + HOVER[0]).min(HOVER[1]);
   for (index, quad) in quads.chunks_exact_mut(QUAD_BYTES).enumerate() {
      let color = read4(quad, COLOR);
      if quad[KIND..KIND + 4] != [0; 4] || !same(color, [hue, saturation, lightness, 1.0]) {
         continue;
      }
      let bounds = read4(quad, BOUNDS);
      if !shadows.iter().any(|shadow| casts(*shadow, bounds)) {
         continue;
      }
      save(index * QUAD_BYTES + COLOR, color);
      write4(quad, COLOR, [hue, saturation, lightness, alpha]);
   }
}

fn covers(area: [f32; 4], bounds: [f32; 4]) -> bool {
   holds(area, bounds) && bounds[2] >= area[2] * MOST_OF[0] && bounds[3] >= area[3] * MOST_OF[1]
}

pub(super) fn uncover(
   quads: &mut [u8],
   areas: &[[f32; 4]],
   window: f32,
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   let [wide, _] = size_of_scene(quads);
   let scale = wide / window.max(1.0);
   for (index, quad) in quads.chunks_exact_mut(QUAD_BYTES).enumerate() {
      let color = read4(quad, COLOR);
      if quad[KIND..KIND + 4] != [0; 4]
         || color[3] <= 0.0
         || (color[3] - BACKING).abs() < SAME / 2.0
      {
         continue;
      }
      let bounds = seen(read4(quad, BOUNDS), read4(quad, MASK));
      if areas
         .iter()
         .any(|area| covers(area.map(|side| side * scale), bounds))
      {
         save(index * QUAD_BYTES + COLOR, color);
         write4(quad, COLOR, [color[0], color[1], color[2], 0.0]);
      }
   }
}

pub(super) fn seen([x, y, w, h]: [f32; 4], [left, top, wide, tall]: [f32; 4]) -> [f32; 4] {
   let (near, high) = (x.max(left), y.max(top));
   [
      near,
      high,
      (x + w).min(left + wide) - near,
      (y + h).min(top + tall) - high,
   ]
}

fn own_paint(argb: u32) -> [f32; 4] {
   let [hue, saturation, lightness, _] = argb_as_hsla(argb | SOLID);
   [
      hue,
      saturation,
      lightness,
      f32::from(argb.to_be_bytes()[0]) / 255.0,
   ]
}

fn board_paint(call: u32, board: u32) -> Option<[f32; 4]> {
   if board != 0 {
      return Some(own_paint(board));
   }
   (call != 0).then(|| own_paint(call | SOLID))
}

pub(super) fn holds(outer: [f32; 4], inner: [f32; 4]) -> bool {
   inner[0] >= outer[0] - 1.0
      && inner[1] >= outer[1] - 1.0
      && inner[0] + inner[2] <= outer[0] + outer[2] + 1.0
      && inner[1] + inner[3] <= outer[1] + outer[3] + 1.0
}

fn is_stage(
   [_, _, w, h]: [f32; 4],
   [_, saturation, lightness, alpha]: [f32; 4],
   [wide, tall]: [f32; 2],
) -> bool {
   saturation == 0.0
      && lightness == 0.0
      && alpha >= 1.0
      && w >= wide * STAGE[0]
      && h >= tall * STAGE[1]
}

fn is_inset([left, top, wide, tall]: [f32; 4], [x, y, w, h]: [f32; 4]) -> bool {
   x > left + 1.0 && y > top + 1.0 && x + w < left + wide - 1.0 && y + h < top + tall - 1.0
}

fn spans(stage: [f32; 4], bounds: [f32; 4]) -> bool {
   holds(stage, bounds) && bounds[2] >= stage[2] - 1.0
}

fn is_shade(quad: &[u8]) -> bool {
   FADE.into_iter().all(|at| {
      let [_, saturation, lightness, _] = read4(quad, at);
      saturation == 0.0 && lightness == 0.0
   })
}

fn is_black([_, saturation, lightness, alpha]: [f32; 4]) -> bool {
   saturation == 0.0 && lightness == 0.0 && alpha >= 1.0
}

fn is_side_window(
   bounds: [f32; 4],
   mask: [f32; 4],
   color: [f32; 4],
   panel_gray: Option<[f32; 4]>,
) -> bool {
   let [_, _, w, h] = bounds;
   if w < POPUP[0] || h < POPUP[1] || color[3] < 1.0 {
      return false;
   }
   is_black(color)
      || panel_gray.is_some_and(|gray| same(color, gray)) && clipped_inside(bounds, mask)
}

fn over_popup(outer: [f32; 4], bounds: [f32; 4], shadows: &[[f32; 4]]) -> bool {
   let around = holds(bounds, outer);
   let within = holds(outer, bounds);
   if around {
      return !within;
   }
   within && shadows.iter().any(|shadow| casts(*shadow, bounds))
}

fn apart([left, top, wide, tall]: [f32; 4], [x, y, w, h]: [f32; 4]) -> bool {
   x + w <= left + 1.0 || left + wide <= x + 1.0 || y + h <= top + 1.0 || top + tall <= y + 1.0
}

fn casts([left, top, wide, tall]: [f32; 4], [x, y, w, h]: [f32; 4]) -> bool {
   (wide - w).abs() <= 1.0
      && (tall - h).abs() <= 1.0
      && (left - x).abs() <= SHADOW_SHIFT
      && (top - y).abs() <= SHADOW_SHIFT
}

fn is_neutral([_, saturation, lightness, alpha]: [f32; 4]) -> bool {
   alpha >= 1.0 && saturation <= NEUTRAL[0] && lightness <= NEUTRAL[1]
}

fn clipped_inside([x, y, w, h]: [f32; 4], [left, top, wide, tall]: [f32; 4]) -> bool {
   [left - x, top - y, x + w - left - wide, y + h - top - tall]
      .iter()
      .all(|inset| (POPUP_INSET[0]..=POPUP_INSET[1]).contains(inset))
}

fn is_faint([hue, saturation, lightness, alpha]: [f32; 4], faint: [f32; 4]) -> bool {
   alpha > 0.0 && alpha <= faint[3] + SAME && same([hue, saturation, lightness, faint[3]], faint)
}

pub(super) fn dims(
   [x, y, w, h]: [f32; 4],
   [_, _, _, alpha]: [f32; 4],
   [wide, tall]: [f32; 2],
) -> bool {
   alpha > 0.05
      && alpha < 0.99
      && x <= 1.0
      && y <= tall * TITLE_BAR
      && x + w >= wide - 1.0
      && y + h >= tall - 1.0
}

pub(super) fn same(left: [f32; 4], right: [f32; 4]) -> bool {
   left
      .iter()
      .zip(right)
      .all(|(left, right)| (left - right).abs() <= SAME)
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

   fn quad(bounds: [f32; 4], color: [f32; 4]) -> [u8; QUAD_BYTES] {
      let mut quad = [0; QUAD_BYTES];
      write4(&mut quad, BOUNDS, bounds);
      write4(&mut quad, MASK, WHOLE);
      write4(&mut quad, COLOR, color);
      quad
   }

   fn filled(quads: &[[u8; QUAD_BYTES]]) -> Vec<[f32; 4]> {
      filled_with(&LOOK, Backgrounds::default(), quads)
   }

   fn filled_with(
      look: &Surfaces,
      backgrounds: Backgrounds,
      quads: &[[u8; QUAD_BYTES]],
   ) -> Vec<[f32; 4]> {
      let mut all = quads.concat();
      let before = all.clone();
      let mut saved = Vec::new();
      recolor(&mut all, look, backgrounds, &[], &mut |at, color| {
         saved.push((at, color))
      });
      let colors = all
         .chunks_exact(QUAD_BYTES)
         .map(|quad| read4(quad, COLOR))
         .collect();
      for (at, color) in saved {
         write4(&mut all, at, color);
      }
      assert_eq!(all, before);
      colors
   }

   #[test]
   fn only_what_lies_over_the_dimmed_app_gets_solid() {
      let faint = argb_as_hsla(LOOK.windows & RGB | FAINT);
      let panel = argb_as_hsla(LOOK.panel);
      let dim = [0.0, 0.0, 0.0, 0.8];
      let colors = filled(&[
         quad(WHOLE, argb_as_hsla(LOOK.frame)),
         quad([300.0, 32.0, 700.0, 768.0], faint),
         quad(INSIDE, panel),
         quad([0.0, 32.0, 1000.0, 768.0], dim),
         quad([49.0, 41.0, 250.0, 700.0], faint),
         quad(INSIDE, panel),
         quad(INSIDE, [0.1, 0.5, 0.5, 1.0]),
      ]);
      let windows = argb_as_hsla(LOOK.windows);
      let expected = [
         argb_as_hsla(LOOK.frame),
         faint,
         panel,
         dim,
         windows,
         windows,
         [0.1, 0.5, 0.5, 1.0],
      ];
      assert!(
         colors
            .iter()
            .zip(expected)
            .all(|(color, expected)| same(*color, expected)),
         "{colors:?}"
      );
   }

   const NOTHING: Surfaces = Surfaces {
      gap:      0.0,
      round:    0.0,
      frame:    0,
      servers:  0,
      channels: 0,
      chat:     0,
      members:  0,
      panel:    0,
      menus:    0,
      windows:  0,
      profile:  0,
      call:     0,
   };
   const USUAL: Backgrounds = Backgrounds {
      pages: [0xFF10_1011, 0xFF14_1417, 0xFF18_181A],
      cards: [0xFF1A_1A1D, 0xFF1C_1C1F],
      board: 0,
   };

   #[test]
   fn an_own_window_color_stays_in_the_window() {
      let dim = [0.0, 0.0, 0.0, 0.8];
      let menu = argb_as_hsla(USUAL.cards[0]);
      let [first, second, third] = USUAL.pages.map(argb_as_hsla);
      let quads = [
         quad([300.0, 32.0, 700.0, 768.0], second),
         quad(INSIDE, third),
         quad(WHOLE, dim),
         quad([49.0, 41.0, 250.0, 700.0], second),
         quad([299.0, 41.0, 600.0, 700.0], third),
         quad(INSIDE, first),
         quad(INSIDE, menu),
      ];
      let look = Surfaces {
         windows: 0xFF10_3040,
         ..NOTHING
      };
      let own = argb_as_hsla(look.windows);
      let colors = filled_with(&look, USUAL, &quads);
      let expected = [second, third, dim, own, own, own, menu];
      assert!(
         colors
            .iter()
            .zip(expected)
            .all(|(color, expected)| same(*color, expected)),
         "{colors:?}"
      );
      for look in [
         Surfaces {
            menus: 0xFF10_3040,
            ..NOTHING
         },
         Surfaces {
            call: 0xFF10_3040,
            ..NOTHING
         },
         NOTHING,
      ] {
         let colors = filled_with(&look, USUAL, &quads);
         let expected = [second, third, dim, second, third, first, menu];
         assert!(
            colors
               .iter()
               .zip(expected)
               .all(|(color, expected)| same(*color, expected)),
            "{colors:?}"
         );
      }
   }

   #[test]
   fn fading_edges_in_the_window_follow_its_color() {
      let dim = [0.0, 0.0, 0.0, 0.8];
      let page = argb_as_hsla(USUAL.pages[1]);
      let clear = [page[0], page[1], page[2], 0.0];
      let other = [0.1, 0.5, 0.5, 1.0];
      let faded = |from, to| {
         let mut quad = quad(INSIDE, [0.0; 4]);
         quad[KIND..KIND + 4].copy_from_slice(&FADING.to_ne_bytes());
         write4(&mut quad, FADE[0], from);
         write4(&mut quad, FADE[1], to);
         quad
      };
      let stops = |look: &Surfaces| {
         let mut all = [
            faded(page, clear),
            quad(WHOLE, dim),
            faded(page, clear),
            faded(other, page),
         ]
         .concat();
         let before = all.clone();
         let mut saved = Vec::new();
         recolor(&mut all, look, USUAL, &[], &mut |at, color| {
            saved.push((at, color))
         });
         let found = [0, 2, 3].map(|index| FADE.map(|at| read4(&all[index * QUAD_BYTES..], at)));
         for (at, color) in saved {
            write4(&mut all, at, color);
         }
         assert_eq!(all, before);
         found
      };
      let look = Surfaces {
         windows: 0xFF10_3040,
         ..NOTHING
      };
      let own = argb_as_hsla(look.windows);
      let [hue, saturation, lightness, _] = own;
      assert_eq!(stops(&look), [
         [page, clear],
         [own, [hue, saturation, lightness, 0.0]],
         [other, own]
      ]);
      let usual = [[page, clear], [page, clear], [other, page]];
      assert_eq!(stops(&NOTHING), usual);
      assert_eq!(
         stops(&Surfaces {
            panel: 0xFF1B_0E11,
            ..look
         }),
         usual
      );
   }

   #[test]
   fn an_own_card_color_stays_in_the_card() {
      let look = Surfaces {
         profile: 0xFF10_3040,
         ..NOTHING
      };
      let menu = argb_as_hsla(USUAL.cards[0]);
      let page = argb_as_hsla(USUAL.pages[1]);
      let mark = argb_as_hsla(card_mark(look.profile));
      let colors = filled_with(&look, USUAL, &[
         quad(INSIDE, menu),
         quad([50.0, 50.0, 300.0, 400.0], mark),
         quad([51.0, 51.0, 298.0, 398.0], menu),
         quad([100.0, 300.0, 50.0, 50.0], page),
         quad([500.0, 300.0, 50.0, 50.0], menu),
      ]);
      let expected = [menu, mark, argb_as_hsla(look.profile), page, menu];
      assert!(
         colors
            .iter()
            .zip(expected)
            .all(|(color, expected)| same(*color, expected)),
         "{colors:?}"
      );
   }

   #[test]
   fn an_own_call_color_stays_in_the_call() {
      let look = Surfaces {
         call: 0xFF10_3040,
         ..NOTHING
      };
      let black = [0.0, 0.0, 0.0, 1.0];
      let page = argb_as_hsla(USUAL.pages[1]);
      let menu = argb_as_hsla(USUAL.cards[0]);
      let colors = filled_with(&look, USUAL, &[
         quad(WHOLE, page),
         quad([300.0, 32.0, 700.0, 768.0], black),
         quad(INSIDE, black),
         quad(INSIDE, menu),
      ]);
      let expected = [page, argb_as_hsla(look.call), black, menu];
      assert!(
         colors
            .iter()
            .zip(expected)
            .all(|(color, expected)| same(*color, expected)),
         "{colors:?}"
      );
   }

   #[test]
   fn a_full_design_does_not_need_the_usual_colors() {
      let dim = [0.0, 0.0, 0.0, 0.8];
      let look = Surfaces {
         chat: 0xFF12_0A0C,
         panel: 0xFF1B_0E11,
         ..LOOK
      };
      let backgrounds = Backgrounds {
         pages: [
            look.windows & RGB | FAINT,
            look.chat & RGB | NEARLY_SOLID,
            look.panel,
         ],
         cards: [look.menus; 2],
         board: 0,
      };
      let quads = [
         quad(INSIDE, argb_as_hsla(look.panel)),
         quad(WHOLE, dim),
         quad(INSIDE, argb_as_hsla(look.windows & RGB | FAINT)),
         quad(INSIDE, argb_as_hsla(look.chat & RGB | NEARLY_SOLID)),
         quad(INSIDE, argb_as_hsla(look.panel)),
         quad(INSIDE, argb_as_hsla(look.menus)),
         quad(
            [50.0, 50.0, 300.0, 400.0],
            argb_as_hsla(card_mark(look.profile)),
         ),
         quad([51.0, 51.0, 298.0, 398.0], argb_as_hsla(look.menus)),
      ];
      let before = filled_with(&look, Backgrounds::default(), &quads);
      assert_eq!(filled_with(&look, backgrounds, &quads), before);
   }

   #[test]
   fn only_the_backgrounds_over_a_picture_vanish() {
      let solid = [0.5, 0.5, 0.5, 1.0];
      let backing = [0.5, 0.5, 0.5, BACKING];
      let area = [0.0, 100.0, 300.0, 400.0];
      let mut all = [
         quad(WHOLE, solid),
         quad(area, solid),
         quad(area, backing),
         quad([10.0, 120.0, 280.0, 40.0], solid),
      ]
      .concat();
      uncover(
         &mut all,
         &[[0.0, 50.0, 150.0, 200.0]],
         500.0,
         &mut |_, _| {},
      );
      let left = all
         .chunks_exact(QUAD_BYTES)
         .map(|quad| read4(quad, COLOR)[3])
         .collect::<Vec<_>>();
      assert_eq!(left, [1.0, 0.0, BACKING, 1.0]);
   }

   #[test]
   fn hovered_cards_stay_see_through_and_menus_stay_solid() {
      let hover = argb_as_hsla(0xFF20_3040);
      let menu = [400.0, 100.0, 200.0, 300.0];
      let quads = [
         quad(INSIDE, hover),
         quad(menu, hover),
         quad([410.0, 120.0, 180.0, 40.0], hover),
         quad([60.0, 60.0, 50.0, 20.0], [0.1, 0.5, 0.5, 1.0]),
      ]
      .concat();
      let alphas = |card| {
         let mut all = quads.clone();
         see_through(
            &mut all,
            &[[60.0, 61.0, 50.0, 20.0]],
            card,
            0xFF20_3040,
            &mut |_, _| {},
         );
         all.chunks_exact(QUAD_BYTES)
            .map(|quad| read4(quad, COLOR)[3])
            .collect::<Vec<_>>()
      };
      let seen = alphas(0x6610_1010);
      assert!((seen[0] - 0.75).abs() < SAME, "{seen:?}");
      assert_eq!(seen[1..], [1.0, 1.0, 1.0]);
      assert!((alphas(0x0010_1010)[0] - 0.35).abs() < SAME);
   }

   #[test]
   fn only_the_large_black_area_of_a_call_gets_the_call_color() {
      let black = [0.0, 0.0, 0.0, 1.0];
      let own = argb_as_hsla(0xFF00_0001);
      let colors = filled(&[
         quad(WHOLE, own),
         quad([300.0, 32.0, 700.0, 768.0], black),
         quad(INSIDE, black),
      ]);
      let expected = [own, argb_as_hsla(LOOK.call), black];
      assert!(
         colors
            .iter()
            .zip(expected)
            .all(|(color, expected)| same(*color, expected)),
         "{colors:?}"
      );
   }

   fn shade(bounds: [f32; 4], from: [f32; 4], to: [f32; 4]) -> [u8; QUAD_BYTES] {
      let mut quad = quad(bounds, [0.0; 4]);
      quad[KIND..KIND + 4].copy_from_slice(&FADING.to_ne_bytes());
      write4(&mut quad, FADE[0], from);
      write4(&mut quad, FADE[1], to);
      quad
   }

   #[test]
   fn fading_edges_of_an_area_follow_its_color() {
      let page = argb_as_hsla(USUAL.pages[1]);
      let clear = [page[0], page[1], page[2], 0.0];
      let stops = |chat: u32| {
         let own = argb_as_hsla(chat);
         let mut quads = [
            shade([447.0, 865.0, 354.0, 16.0], clear, page),
            quad([447.0, 82.0, 370.0, 849.0], own),
            shade([650.0, 45.0, 8.0, 24.0], clear, page),
            shade([447.0, 865.0, 354.0, 16.0], clear, page),
         ]
         .concat();
         recolor(
            &mut quads,
            &Surfaces { chat, ..NOTHING },
            USUAL,
            &[],
            &mut |_, _| {},
         );
         [0, 2, 3].map(|index| FADE.map(|at| read4(&quads[index * QUAD_BYTES..], at)))
      };
      for chat in [0xFF20_60A0, 0x8020_60A0] {
         let [hue, saturation, lightness, alpha] = argb_as_hsla(chat);
         let own = [[hue, saturation, lightness, 0.0], [
            hue, saturation, lightness, alpha,
         ]];
         assert_eq!(stops(chat), [[clear, page], [clear, page], own]);
      }
   }

   #[test]
   fn the_dark_edges_of_a_call_follow_its_color() {
      let black = |alpha: f32| [0.0, 0.0, 0.0, alpha];
      let purple = [0.82, 0.3, 0.1, 1.0];
      let all = [
         shade([447.0, 33.0, 635.0, 30.0], black(1.0), black(0.738)),
         quad([0.0, 0.0, 1082.0, 931.0], [0.6, 0.1, 0.1, 1.0]),
         quad([447.0, 33.0, 635.0, 898.0], black(1.0)),
         shade([447.0, 33.0, 635.0, 30.0], black(1.0), black(0.738)),
         shade([447.0, 901.0, 635.0, 30.0], black(0.738), black(1.0)),
         shade([455.0, 97.0, 619.0, 24.0], purple, purple),
         shade([447.0, 223.0, 635.0, 24.0], purple, purple),
         shade([826.0, 449.0, 248.0, 40.0], black(0.0), black(0.2)),
         shade([0.0, 764.0, 72.0, 16.0], black(0.0), black(1.0)),
      ]
      .concat();
      let stops = |call: u32| {
         let mut quads = all.clone();
         let mut saved = Vec::new();
         let look = Surfaces { call, ..NOTHING };
         recolor(
            &mut quads,
            &look,
            Backgrounds::default(),
            &[],
            &mut |at, color| saved.push((at, color)),
         );
         let found = [0, 3, 4, 5, 6, 7, 8]
            .map(|index| FADE.map(|at| read4(&quads[index * QUAD_BYTES..], at)));
         for (at, color) in saved {
            write4(&mut quads, at, color);
         }
         assert_eq!(quads, all);
         found
      };
      let rest = [[purple; 2], [purple; 2], [black(0.0), black(0.2)], [
         black(0.0),
         black(1.0),
      ]];
      let clear = stops(0x0010_2030);
      assert_eq!(clear[0], [black(1.0), black(0.738)]);
      assert!(
         clear[1..3].iter().flatten().all(|stop| stop[3] == 0.0),
         "{clear:?}"
      );
      assert_eq!(clear[3..], rest);
      let [hue, saturation, lightness, half] = own_paint(0x8010_2030);
      let own = |alpha: f32| [hue, saturation, lightness, alpha * half];
      let seen = stops(0x8010_2030);
      assert_eq!(seen[1..3], [[own(1.0), own(0.738)], [own(0.738), own(1.0)]]);
      assert_eq!(seen[3..], rest);
      assert_eq!(stops(0)[1..3], [[black(1.0), black(0.738)], [
         black(0.738),
         black(1.0)
      ]]);
   }

   #[test]
   fn tiles_stay_black_and_the_soundboard_stays_solid_at_any_window_width() {
      let black = [0.0, 0.0, 0.0, 1.0];
      let gray = argb_as_hsla(0xFF18_181A);
      let colors = |wide: f32, tile: [f32; 4], popup: [f32; 4], call: u32, board: u32| {
         let mut quads = [
            quad([0.0, 0.0, wide, 931.0], gray),
            quad([447.0, 33.0, wide - 447.0, 898.0], black),
            quad(tile, black),
            shade([447.0, 33.0, wide - 447.0, 30.0], black, black),
            shade([447.0, 802.0, wide - 447.0, 12.0], [0.0; 4], black),
            quad(popup, black),
            quad(popup, black),
         ]
         .concat();
         let look = Surfaces { call, ..NOTHING };
         recolor(
            &mut quads,
            &look,
            Backgrounds {
               board,
               ..Backgrounds::default()
            },
            &[],
            &mut |_, _| {},
         );
         [1, 2, 5, 6].map(|index| read4(&quads[index * QUAD_BYTES..], COLOR))
      };
      let narrow = |call, board| {
         colors(
            1082.0,
            [455.0, 485.0, 619.0, 380.0],
            [543.0, 334.0, 531.0, 520.0],
            call,
            board,
         )
      };
      let broad = |call, board| {
         colors(
            1884.0,
            [1169.0, 261.0, 707.0, 417.0],
            [1000.0, 334.0, 531.0, 520.0],
            call,
            board,
         )
      };
      let solid = own_paint(0xFF10_2030);
      let clear = [solid[0], solid[1], solid[2], 0.0];
      let own = own_paint(0x8030_2010);
      let own_clear = [own[0], own[1], own[2], 0.0];
      for seen in [&narrow as &dyn Fn(u32, u32) -> [[f32; 4]; 4], &broad] {
         assert_eq!(seen(0x0010_2030, 0), [
            own_paint(0x0010_2030),
            black,
            solid,
            clear
         ]);
         assert_eq!(seen(0, 0x8030_2010), [black, black, own, own_clear]);
         assert_eq!(seen(0, 0), [black; 4]);
      }
   }

   #[test]
   fn a_call_color_with_no_alpha_is_fully_see_through() {
      assert_eq!(own_paint(0x0002_0202)[3], 0.0);
      assert!((own_paint(0x2E02_0202)[3] - 46.0 / 255.0).abs() < 0.001);
      assert_eq!(own_paint(0xFF10_2030)[3], 1.0);
   }

   #[test]
   fn the_black_soundboard_of_a_call_stays_solid_over_a_see_through_call() {
      let black = [0.0, 0.0, 0.0, 1.0];
      let gray = argb_as_hsla(0xFF18_181A);
      let mut quads = [
         quad([0.0, 0.0, 1767.0, 882.0], gray),
         quad([0.0, 0.0, 1000.0, 330.0], black),
         quad([575.0, 8.0, 380.0, 520.0], black),
         quad([575.0, 8.0, 380.0, 520.0], black),
         quad([600.0, 72.0, 340.0, 32.0], black),
         quad([10.0, 290.0, 140.0, 50.0], black),
         quad([600.0, 104.0, 147.0, 40.0], gray),
      ]
      .concat();
      let look = Surfaces {
         call: 0x4010_2030,
         ..NOTHING
      };
      recolor(
         &mut quads,
         &look,
         Backgrounds::default(),
         &[],
         &mut |_, _| {},
      );
      let colors = quads
         .chunks_exact(QUAD_BYTES)
         .map(|quad| read4(quad, COLOR))
         .collect::<Vec<_>>();
      let call = own_paint(0x4010_2030);
      let board = own_paint(0xFF10_2030);
      let clear = [board[0], board[1], board[2], 0.0];
      assert_eq!(colors, [gray, call, board, clear, clear, black, gray]);
   }

   #[test]
   fn the_soundboard_keeps_its_round_corners() {
      let black = [0.0, 0.0, 0.0, 1.0];
      let bounds = [543.0, 334.0, 531.0, 520.0];
      let piece = |mask: [f32; 4]| {
         let mut quad = quad(bounds, black);
         write4(&mut quad, MASK, mask);
         quad
      };
      let pieces = [
         [546.3, 337.3, 524.3, 513.3],
         [543.0, 334.0, 531.0, 3.3],
         [543.0, 850.7, 531.0, 3.3],
         [543.0, 337.3, 3.3, 513.3],
         [1070.7, 337.3, 3.3, 513.3],
      ];
      let mut quads = [quad([447.0, 33.0, 635.0, 898.0], black)]
         .into_iter()
         .chain(pieces.map(piece))
         .chain([piece(pieces[0])])
         .collect::<Vec<_>>()
         .concat();
      let look = Surfaces {
         call: 0x4010_2030,
         ..NOTHING
      };
      recolor(
         &mut quads,
         &look,
         Backgrounds::default(),
         &[],
         &mut |_, _| {},
      );
      let colors = quads
         .chunks_exact(QUAD_BYTES)
         .map(|quad| read4(quad, COLOR))
         .collect::<Vec<_>>();
      let board = own_paint(0xFF10_2030);
      assert_eq!(colors[1..6], [board; 5]);
      assert_eq!(colors[6], [board[0], board[1], board[2], 0.0]);
   }

   #[test]
   fn an_own_soundboard_color_leaves_the_call_alone() {
      let black = [0.0, 0.0, 0.0, 1.0];
      let gray = argb_as_hsla(0xFF18_181A);
      let quads = [
         quad([0.0, 0.0, 1767.0, 882.0], gray),
         quad([0.0, 0.0, 1000.0, 330.0], black),
         quad([575.0, 8.0, 380.0, 520.0], black),
         quad([600.0, 104.0, 147.0, 40.0], gray),
      ]
      .concat();
      let colors = |call: u32, board: u32| {
         let mut all = quads.clone();
         let look = Surfaces { call, ..NOTHING };
         recolor(
            &mut all,
            &look,
            Backgrounds {
               board,
               ..Backgrounds::default()
            },
            &[],
            &mut |_, _| {},
         );
         all.chunks_exact(QUAD_BYTES)
            .map(|quad| read4(quad, COLOR))
            .collect::<Vec<_>>()
      };
      let own = own_paint(0x8030_2010);
      let button = [gray[0], gray[1], gray[2], own[3] + POPUP_BUTTON];
      assert_eq!(colors(0x0010_2030, 0x8030_2010), [
         gray,
         own_paint(0x0010_2030),
         own,
         button
      ]);
      assert_eq!(colors(0, 0x8030_2010), [gray, black, own, button]);
      assert_eq!(colors(0, 0), [gray, black, black, gray]);
   }

   #[test]
   fn menus_and_dialogs_over_the_soundboard_keep_their_colors() {
      let black = [0.0, 0.0, 0.0, 1.0];
      let gray = argb_as_hsla(0xFF18_181A);
      let menu = [620.0, 120.0, 220.0, 160.0];
      let mut quads = [
         quad([0.0, 0.0, 1767.0, 882.0], gray),
         quad([575.0, 8.0, 380.0, 520.0], black),
         quad([600.0, 72.0, 340.0, 32.0], black),
         quad(menu, black),
         quad([630.0, 130.0, 200.0, 30.0], black),
         quad([0.0, 0.0, 1767.0, 882.0], [0.0, 0.0, 0.0, 0.5]),
         quad([600.0, 300.0, 300.0, 40.0], black),
      ]
      .concat();
      let look = Surfaces {
         call: 0x4010_2030,
         ..NOTHING
      };
      let shadows = [[menu[0] + 2.0, menu[1] + 4.0, menu[2], menu[3]]];
      recolor(
         &mut quads,
         &look,
         Backgrounds::default(),
         &shadows,
         &mut |_, _| {},
      );
      let colors = quads
         .chunks_exact(QUAD_BYTES)
         .map(|quad| read4(quad, COLOR))
         .collect::<Vec<_>>();
      let board = own_paint(0xFF10_2030);
      let clear = [board[0], board[1], board[2], 0.0];
      assert_eq!(colors, [
         gray,
         board,
         clear,
         black,
         black,
         [0.0, 0.0, 0.0, 0.5],
         black
      ]);
   }

   #[test]
   fn the_gray_soundboard_of_the_voice_panel_stays_solid_too() {
      let gray = argb_as_hsla(0xFF18_181A);
      let clipped = |bounds: [f32; 4], color| {
         let mut quad = quad(bounds, color);
         write4(&mut quad, MASK, [
            bounds[0] + 3.4,
            bounds[1] + 3.3,
            bounds[2] - 6.8,
            bounds[3] - 6.6,
         ]);
         quad
      };
      let mut quads = [
         quad([0.0, 0.0, 300.0, 800.0], gray),
         clipped([394.0, 244.0, 380.0, 520.0], gray),
         quad([420.0, 300.0, 340.0, 32.0], gray),
         quad([420.0, 340.0, 147.0, 40.0], argb_as_hsla(0xFF1A_1A1D)),
         quad([397.0, 300.0, 44.0, 460.0], argb_as_hsla(0xFF10_1011)),
      ]
      .concat();
      let look = Surfaces {
         call: 0x4010_2030,
         ..NOTHING
      };
      let backgrounds = Backgrounds {
         pages: [0xFF10_1011, 0xFF14_1417, 0xFF18_181A],
         ..Backgrounds::default()
      };
      recolor(&mut quads, &look, backgrounds, &[], &mut |_, _| {});
      let colors = quads
         .chunks_exact(QUAD_BYTES)
         .map(|quad| read4(quad, COLOR))
         .collect::<Vec<_>>();
      let board = own_paint(0xFF10_2030);
      let clear = [board[0], board[1], board[2], 0.0];
      assert_eq!(colors, [
         gray,
         board,
         clear,
         argb_as_hsla(0xFF1A_1A1D),
         clear
      ]);
   }

   #[test]
   fn the_short_call_area_of_a_dm_gets_the_call_color() {
      let black = [0.0, 0.0, 0.0, 1.0];
      let own = argb_as_hsla(0xFF00_0001);
      let colors = filled(&[
         quad(WHOLE, own),
         quad([320.0, 48.0, 680.0, 170.0], black),
         quad([320.0, 48.0, 680.0, 90.0], black),
      ]);
      let expected = [own, argb_as_hsla(LOOK.call), black];
      assert!(
         colors
            .iter()
            .zip(expected)
            .all(|(color, expected)| same(*color, expected)),
         "{colors:?}"
      );
   }

   #[test]
   fn menu_color_turns_into_profile_color_only_inside_the_card() {
      let menus = argb_as_hsla(LOOK.menus);
      let profile = argb_as_hsla(LOOK.profile);
      let mark = argb_as_hsla(card_mark(LOOK.profile));
      let colors = filled(&[
         quad(INSIDE, menus),
         quad([50.0, 50.0, 300.0, 400.0], mark),
         quad([51.0, 51.0, 298.0, 398.0], menus),
         quad(INSIDE, profile),
         quad([100.0, 300.0, 50.0, 50.0], menus),
         quad([100.0, 300.0, 400.0, 50.0], menus),
      ]);
      let expected = [menus, mark, profile, profile, profile, menus];
      assert!(
         colors
            .iter()
            .zip(expected)
            .all(|(color, expected)| same(*color, expected)),
         "{colors:?}"
      );
   }
}
