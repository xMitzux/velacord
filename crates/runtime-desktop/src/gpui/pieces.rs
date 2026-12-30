use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::{
      Arc,
      OnceLock,
   },
   time::Instant,
};

use super::{
   chrome::{
      Hsla,
      Ui,
      faded,
   },
   markup,
   pictures::{
      can_draw_svg,
      picture_in_size,
      svg_as_any,
   },
   raw::{
      BareBox,
      FULL_WIDTH,
      RawElement,
      argb_as_hsla,
      gpui_px,
      gpui_rems,
      zoomed,
   },
   style::{
      ABSOLUTE,
      HIDDEN,
      Style,
   },
   toolkit::toolkit,
};
use crate::{
   mana_theme::{
      color_as_hsla,
      velacord_palette,
   },
   markup::ReadyWords,
};

pub const PIECE_HEIGHT: f32 = 13.0;
const NOTE_PX: f32 = 12.0;
const PICTURE_LINE_PX: f32 = 15.0;

pub const fn icon_px(font: f32) -> f32 {
   font + 3.0
}

pub struct Line {
   pub text:   String,
   pub color:  Option<u32>,
   pub markup: Option<Arc<ReadyWords>>,
   pub pieces: Vec<Piece>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
   pub icons: Vec<Icon>,
   pub color: Option<u32>,
   pub text:  String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
   pub color:      Option<u32>,
   pub uri:        Option<Arc<str>>,
   pub frame_time: u32,
   pub frames:     Arc<[&'static str]>,
   pub radius:     u8,
   pub tip:        Option<Arc<str>>,
}

impl Icon {
   fn nth_frame(&self, milliseconds: u64) -> &'static str {
      let count = self.frames.len().max(1) as u64;
      let at = milliseconds / u64::from(self.frame_time.max(1)) % count;
      self.frames[usize::try_from(at).unwrap_or(0)]
   }

   pub fn path(&self) -> &'static str {
      self.nth_frame(millis_now())
   }

   fn drawn(&self, size: f32, color: Hsla) -> Option<RawElement> {
      let square = [zoomed(size); 2];
      let round = zoomed(f32::from(self.radius).min(size / 2.0));
      let picture = self
         .uri
         .as_deref()
         .and_then(|uri| picture_in_size(uri, square, round));
      picture.or_else(|| {
         if self.frames.len() > 1 {
            MOVED.set(true);
         }
         svg_as_any(
            self.path(),
            square[0],
            self.color.map_or(color, argb_as_hsla),
         )
      })
   }
}

thread_local! {
   static MOVED: Cell<bool> = const { Cell::new(false) };
}

pub fn claim_moving() -> bool {
   MOVED.replace(false)
}

pub fn millis_now() -> u64 {
   static START: OnceLock<Instant> = OnceLock::new();
   let passed = START.get_or_init(Instant::now).elapsed();
   u64::try_from(passed.as_millis()).unwrap_or(u64::MAX)
}

fn quiet() -> Hsla {
   faded(color_as_hsla(velacord_palette().quiet_text), 0.85)
}

impl Ui {
   fn pieces(&self, pieces: &[Piece], font: f32, weight: Option<f32>) -> BareBox {
      let row = |gap| self.kit.lined_up(zoomed(gap), false);
      let zooming = self.following_zoom();
      let drawn = pieces.iter().filter_map(|piece| {
         let color = piece.color.map_or_else(quiet, argb_as_hsla);
         if !piece.icons.is_empty() && can_draw_svg() {
            let mut icons = row(2.0);
            for icon in &piece.icons {
               if let Some(mut icon) = icon.drawn(icon_px(font), color) {
                  super::append_any(&mut icons, &mut icon);
               }
            }
            return Some(icons);
         }
         let has_text = !piece.text.is_empty();
         has_text.then(|| zooming.line(&piece.text, color, font, weight))?
      });
      row(4.0).with_all(drawn)
   }

   fn note(&self, line: &Line, message: u64) -> Vec<BareBox> {
      if !line.pieces.is_empty() {
         return vec![self.pieces(&line.pieces, PICTURE_LINE_PX, None)];
      }
      if let Some(markup) = &line.markup {
         return vec![markup::draw(self, markup, message, line.color)];
      }
      let color = line.color.map_or_else(quiet, argb_as_hsla);
      let lines = line.text.lines().filter(|line| !line.is_empty());
      lines
         .filter_map(|line| self.text(line, color, NOTE_PX))
         .collect()
   }

   fn notes(&self, stack: BareBox, lines: &[Line], message: u64) -> BareBox {
      let notes = lines.iter().flat_map(|line| self.note(line, message));
      stack.with_all(notes)
   }

   unsafe fn wrapped(
      &self,
      place: *mut RawElement,
      wrap: impl FnOnce(RawElement) -> Option<BareBox>,
   ) -> bool {
      let wrapped = wrap(unsafe { ptr::read(place) });
      let is_wrapped = wrapped.is_some();
      if let Some(div) = wrapped {
         unsafe { self.kit.finish(div, place) };
      }
      is_wrapped
   }
}

pub fn enclose_with_extras(
   place: *mut RawElement,
   message: u64,
   (header, lines): (&[Piece], &[Line]),
   tint: Option<u32>,
) -> bool {
   let Some(ui) = Ui::with_text().map(|ui| ui.following_zoom()) else {
      return false;
   };
   let tint = tint.map(argb_as_hsla);
   let notes = || {
      let mut notes = ui.stack(2.0).styled(|s| {
         let sides = s.at.padding.into_iter().skip(1);
         for (side, space) in sides.zip([1.0, 0.25, 4.5]) {
            s.length(side, gpui_rems(space));
         }
      });
      if !header.is_empty() {
         notes = notes.with(ui.pieces(header, NOTE_PX, None));
      }
      ui.notes(notes, lines, message)
   };
   let edge = |color| {
      ui.kit.div().styled(|s| {
         s.set(s.at.position, ABSOLUTE);
         let [top, _, bottom, left] = s.at.inset;
         s.lengths(&[top, bottom, left], gpui_px(0.0));
         s.wide(gpui_px(3.0));
         s.plain_ground(color);
      })
   };
   let wrap = |original| {
      let outer = ui.stack(2.0).styled(|s| {
         if let Some(tint) = tint {
            s.hsla(s.at.text.color, tint);
            s.plain_ground(faded(tint, 0.12));
         }
      });
      let has_notes = !header.is_empty() || !lines.is_empty();
      let outer = outer.holding(original)?.with_all(has_notes.then(notes));
      Some(outer.with_all(tint.map(edge)))
   };
   unsafe { ui.wrapped(place, wrap) }
}

#[cfg(x86_desktop)]
pub fn lines_any(lines: &[Line], message: u64) -> Option<RawElement> {
   let ui = Ui::with_text()?.following_zoom();
   let notes = ui.notes(ui.stack(2.0), lines, message);
   notes
      .styled(|s| s.length(s.at.padding[2], gpui_rems(0.125)))
      .into_element()
}

#[cfg(x86_desktop)]
pub fn pieces_row(pieces: &[Piece]) -> Option<BareBox> {
   Some(Ui::with_text()?.pieces(pieces, PIECE_HEIGHT, None))
}

pub fn attach_parts(div: *mut c_void, pieces: &[Piece], lead: f32) -> bool {
   let Some(ui) = Ui::with_text().filter(|_| !div.is_null()) else {
      return false;
   };
   let row = ui.pieces(pieces, PIECE_HEIGHT, None).styled(|s| {
      if lead > 0.0 {
         s.length(s.at.padding[3], zoomed(lead));
      }
   });
   unsafe { ui.kit.push(div.cast(), &mut ui.kit.element(row)) }
}

pub fn enclose_with_rows(
   place: *mut RawElement,
   drawn: bool,
   rows: &[Vec<Piece>],
   font: f32,
   weight: Option<f32>,
) -> bool {
   let Some(ui) = Ui::with_text().filter(|_| !rows.is_empty()) else {
      return false;
   };
   let rows = || rows.iter().map(|pieces| ui.pieces(pieces, font, weight));
   if !drawn {
      unsafe { ui.kit.finish(ui.stack(6.0).with_all(rows()), place) };
      return true;
   }
   let wrap = |original| Some(ui.stack(6.0).holding(original)?.with_all(rows()));
   unsafe { ui.wrapped(place, wrap) }
}

fn cut_when_narrow(s: &Style) {
   s.shrinks_to_nothing();
   s.set(s.at.overflow.x, HIDDEN);
}

pub fn fade(place: *mut RawElement, alpha: f32, shrink: bool) -> bool {
   let kit = toolkit().filter(|kit| kit.holds_elements() && !place.is_null());
   let Some(ui) = kit.map(Ui::new) else {
      return false;
   };
   let row = if shrink { ui.kit.div() } else { ui.row(0.0) };
   let wrap = |original| {
      Some(row.holding(original)?.styled(|s| {
         s.float(s.at.opacity, alpha);
         if shrink {
            cut_when_narrow(s);
         }
      }))
   };
   unsafe { ui.wrapped(place, wrap) }
}

pub fn dress_label(place: *mut RawElement, start: &[Piece], end: &[Piece], gap: f32) -> bool {
   let Some(ui) = Ui::with_text().filter(|_| !place.is_null()) else {
      return false;
   };
   let row = |spread| ui.kit.lined_up(zoomed(gap), spread);
   let side = |pieces: &[Piece]| {
      let some = !pieces.is_empty();
      some.then(|| ui.pieces(pieces, PIECE_HEIGHT, None))
   };
   let wrap = |original| {
      let label = row(false).with_all(side(start)).holding(original)?;
      let Some(end) = side(end) else {
         return Some(label);
      };
      let whole = row(true).styled(|s| s.wide(FULL_WIDTH));
      let end = end.styled(|s| s.shrink(0.0));
      Some(whole.with(label.styled(cut_when_narrow)).with(end))
   };
   unsafe { ui.wrapped(place, wrap) }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn an_icon_walks_through_its_frames() {
      let icon = |frame_time| {
         Icon {
            frames: Arc::from(["one", "two", "three"]),
            frame_time,
            color: None,
            uri: None,
            radius: 0,
            tip: None,
         }
      };
      let shown = [0, 99, 100, 250, 300].map(|at| icon(100).nth_frame(at));
      assert_eq!(shown, ["one", "one", "two", "three", "one"]);
      assert_eq!(icon(0).nth_frame(4), "two");
   }
}
