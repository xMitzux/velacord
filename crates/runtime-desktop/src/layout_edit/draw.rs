use std::{
   ffi::c_void,
   ptr,
};

use phoenix_themes::Color;

use super::{
   rules::Point,
   scene::{
      Align,
      Cursor,
      Scene,
      Shape,
      Tone,
   },
};
use crate::{
   border_scroll,
   gpui::{
      self,
      BareBox,
      ClosureTable,
      chrome::faded,
      gpui_px,
   },
   layout::Rect,
   mana_theme::{
      color_as_hsla,
      velacord_palette,
   },
   modal,
};

const HIDDEN: u8 = 2;
const CENTER: u8 = 4;
const CENTER_PACKED: u8 = 4;
const NOWRAP: u8 = 1;

static PRESS: ClosureTable = ClosureTable::zst(press as *const c_void);
static MOVE: ClosureTable = ClosureTable::zst(moved as *const c_void);

fn on_accent(accent: Color) -> Color {
   let light = 0.114f32.mul_add(
      f32::from(accent.b),
      0.299f32.mul_add(f32::from(accent.r), 0.587 * f32::from(accent.g)),
   );
   if light > 160.0 {
      Color::rgb(0x10, 0x11, 0x14)
   } else {
      Color::rgb(0xFF, 0xFF, 0xFF)
   }
}

fn color(tone: Tone) -> [f32; 4] {
   let palette = velacord_palette();
   let (color, alpha) = match tone {
      Tone::None => return [0.0; 4],
      Tone::Shade => return [0.0, 0.0, 0.0, 0.12],
      Tone::Card => (palette.raised_back, 1.0),
      Tone::Button => (palette.text, 0.09),
      Tone::Hover => (palette.text, 0.2),
      Tone::Border => (palette.text, 0.2),
      Tone::Accent => (palette.accent, 1.0),
      Tone::AccentSoft => (palette.accent, 0.22),
      Tone::AccentFaint => (palette.accent, 0.1),
      Tone::OnAccent => (on_accent(palette.accent), 1.0),
      Tone::Text => (palette.text, 1.0),
      Tone::Muted => (palette.quiet_text, 1.0),
   };
   faded(color_as_hsla(color), alpha)
}

const fn cursor(cursor: Cursor) -> Option<u8> {
   match cursor {
      Cursor::Arrow => None,
      Cursor::Grab => Some(4),
      Cursor::Point => Some(5),
      Cursor::Across => Some(8),
      Cursor::Down => Some(11),
      Cursor::Falling => Some(12),
      Cursor::Rising => Some(13),
   }
}

fn placed(area: Rect) -> Option<BareBox> {
   let [left, top, wide, tall] = area.numbers();
   gpui::placed([left, top, wide.max(0.0), tall.max(0.0)])
}

fn drawn(shape: &Shape) -> Option<BareBox> {
   let mut div = gpui::flex(placed(shape.area)?)?;
   gpui::dress_box(&mut div, |s| {
      if shape.fill != Tone::None {
         s.plain_ground(color(shape.fill));
      }
      if let Some((tone, wide)) = shape.border {
         s.lengths(&s.at.border.widths, gpui_px(wide));
         s.hsla(s.at.border.color, color(tone));
      }
      s.lengths(&s.at.border.corners, gpui_px(shape.round));
      if let Some(cursor) = cursor(shape.cursor) {
         s.set(s.at.cursor, cursor);
      }
      if let Some((_, tone, size, weight, align)) = &shape.text {
         s.set(s.at.overflow.x, HIDDEN);
         s.set(s.at.overflow.y, HIDDEN);
         s.set(s.at.flex.align, CENTER);
         if *align == Align::Center {
            s.set(s.at.flex.justify, CENTER_PACKED);
         }
         s.set(s.at.text.wrap, NOWRAP);
         s.length(s.at.text.size, gpui_px(*size));
         s.length(s.at.text.height_of_line, gpui_px(size + 4.0));
         s.hsla(s.at.text.color, color(*tone));
         if let Some(field) = s.at.text.weight {
            s.float(field, *weight);
         }
      }
   });
   if let Some((text, ..)) = &shape.text {
      let mut text = gpui::words_as_any(text)?;
      if !gpui::append_any(&mut div, &mut text) {
         return None;
      }
   }
   Some(div)
}

pub fn layer(scene: &Scene, listens: bool) -> Option<BareBox> {
   let mut layer = gpui::covering()?;
   modal::block_mouse(&mut layer);
   if listens {
      modal::eat_presses(&mut layer);
      border_scroll::listen_moves(&mut layer, ptr::dangling_mut::<u8>(), &MOVE);
   }
   for shape in &scene.shapes {
      layer = gpui::append_box(layer, drawn(shape)?);
   }
   if listens {
      for (index, (area, _)) in scene.hits.iter().enumerate() {
         let mut target = placed(*area)?;
         modal::on_mouse_press(&mut target, ptr::without_provenance_mut(index + 1), &PRESS);
         layer = gpui::append_box(layer, target);
      }
   }
   Some(layer)
}

unsafe fn press(
   data: *const u8,
   event: *const u8,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let handled = std::panic::catch_unwind(|| {
      if phase != modal::BUBBLING || event.is_null() || !modal::hovered(hit_area, window) {
         return;
      }
      unsafe { modal::stop_propagation(app) };
      if unsafe { modal::is_left(event) } {
         super::press_at(data.addr().wrapping_sub(1));
      }
   });
   if handled.is_err() {
      log::warn!("layout editor: a press was lost");
   }
}

unsafe fn moved(
   _data: *const u8,
   event: *const u8,
   phase: u8,
   _hitbox: *const c_void,
   _window: *const c_void,
   _app: *mut u8,
) {
   let handled = std::panic::catch_unwind(|| {
      if phase != modal::CAPTURING {
         return;
      }
      if let Some((point, held)) = unsafe { border_scroll::moved(event) } {
         let point: Point = point;
         super::watch(point, held);
      }
   });
   if handled.is_err() {
      log::warn!("layout editor: a move was lost");
   }
}
