#[cfg(windows)] mod liquid;
#[cfg(windows)] mod windows;

use std::sync::Mutex;

use phoenix_runtime::{
   Glass,
   Lens,
   Sight,
};

#[cfg(windows)]
use self::windows::{
   can_show_desktop,
   follow,
   keep,
};
use crate::{
   gpui::{
      BareBox,
      FULL_WIDTH,
      RawElement,
      Style,
      append_any,
      bare_box,
      box_as_any,
      covering,
      dress_box,
      gpui_px,
      placed,
      share_done,
   },
   switches::locked,
};

const RIM: f32 = 0.55;
const SHINE: f32 = 0.5;
const SHEEN: [f32; 2] = [0.22, 0.02];
const DOWNWARDS: f32 = 180.0;
const ACROSS: f32 = 90.0;
const THIN: f32 = 1.0;
const INSIDE_CORNER: f32 = 1.0 - std::f32::consts::FRAC_1_SQRT_2;
const SAME_PLACE: f32 = 0.25;
const ABSOLUTE: u8 = 1;

#[cfg(windows)]
const KIND_OF_BACK: usize = 0xFF;
#[cfg(windows)]
const SOLID_BACK: usize = 0;
#[cfg(windows)]
const CLEAR_BACK: usize = 1;

static WORN: Mutex<Option<Glass>> = Mutex::new(None);
static FLOATS: Mutex<Vec<Float>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pane {
   pub place:     [f32; 4],
   pub round:     f32,
   pub tint:      [f32; 4],
   pub blur:      f32,
   pub lens:      f32,
   pub shadow:    f32,
   pub fade:      f32,
   pub start:     [f32; 2],
   pub is_framed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Above {
   pub covers: Vec<[f32; 4]>,
   pub dim:    [f32; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laid {
   pub panes: Vec<Pane>,
   pub above: Above,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Float {
   pub place: [f32; 4],
   pub round: f32,
}

impl Float {
   fn inside_corners(&self) -> [f32; 4] {
      let [left, top, wide, tall] = self.place;
      let inset = (self.round * INSIDE_CORNER).ceil();
      [
         left + inset,
         top + inset,
         2.0f32.mul_add(-inset, wide).max(0.0),
         2.0f32.mul_add(-inset, tall).max(0.0),
      ]
   }

   fn is_about(&self, other: &Self) -> bool {
      self
         .place
         .iter()
         .zip(other.place)
         .all(|(one, two)| (one - two).abs() <= SAME_PLACE)
   }
}

pub fn set(glass: Option<Glass>) {
   let mut worn = locked(&WORN);
   if *worn == glass {
      return;
   }
   *worn = glass;
   let is_bent = worn.as_ref().is_some_and(|glass| glass.lens.is_some());
   drop(worn);
   if !is_bent {
      leave();
   }
   follow(sight());
   crate::accessories::redraw_all_windows();
}

fn worn() -> Option<Glass> {
   locked(&WORN).clone()
}

fn wanted_lens() -> Option<Lens> {
   locked(&WORN).as_ref()?.lens.clone()
}

pub fn lens() -> Option<Lens> {
   wanted_lens().filter(|_| paints())
}

fn sight() -> Sight {
   worn().map_or(Sight::Hidden, |glass| glass.sight)
}

pub fn is_possible() -> bool {
   can_show_desktop()
}

pub fn shows_desktop() -> bool {
   let sight = sight();
   let shows = sight != Sight::Hidden && can_show_desktop();
   if shows {
      keep(sight);
   }
   shows
}

pub fn is_worn() -> bool {
   locked(&WORN).is_some()
}

pub fn rim() -> Option<f32> {
   worn().map(|glass| RIM * glass.rim).filter(|rim| *rim > 0.0)
}

#[cfg(x86_desktop)]
pub fn can_frost() -> bool {
   crate::blur::ready() && !shows_desktop()
}

#[cfg(not(x86_desktop))]
pub const fn can_frost() -> bool {
   false
}

#[cfg(x86_desktop)]
fn frosted(pane: RawElement) -> Option<RawElement> {
   const FROST: f32 = 28.0;
   crate::blur::backdrop_any(pane, FROST).ok()
}

#[cfg(not(x86_desktop))]
const fn frosted(_: RawElement) -> Option<RawElement> {
   None
}

pub fn remember(floats: Vec<Float>) {
   let mut before = locked(&FLOATS);
   let is_same = before.len() == floats.len()
      && before
         .iter()
         .zip(&floats)
         .all(|(one, two)| one.is_about(two));
   if is_same {
      return;
   }
   *before = floats;
   drop(before);
   crate::accessories::redraw_all_windows();
}

pub fn frost() -> Option<BareBox> {
   if !is_worn() {
      return None;
   }
   let floats = locked(&FLOATS).clone();
   if floats.is_empty() {
      return None;
   }
   let mut root = covering()?;
   for float in floats {
      let pane = placed(float.inside_corners())?;
      if let Some(mut pane) = frosted(box_as_any(pane)?) {
         append_any(&mut root, &mut pane);
      }
   }
   Some(root)
}

#[cfg(windows)]
pub fn see_through(back: usize) -> usize {
   let is_solid = back & KIND_OF_BACK == SOLID_BACK;
   if is_solid && !is_beside() && sight() != Sight::Hidden && can_show_desktop() {
      back | CLEAR_BACK
   } else {
      back
   }
}

const fn white(strength: f32) -> [f32; 4] {
   [0.0, 0.0, 1.0, strength]
}

pub fn lay_on(div: &mut BareBox, inset: [f32; 4], round: f32) {
   let Some(glass) = worn().filter(|glass| glass.lens.is_none() || !paints()) else {
      return;
   };
   let sheet = |look: &dyn Fn(&Style)| {
      piece(|style| {
         style.set(style.at.position, ABSOLUTE);
         for (side, inset) in style.at.inset.into_iter().zip(inset) {
            style.length(side, gpui_px(inset));
         }
         style.round(round);
         look(style);
      })
   };
   let sheen = (glass.sheen > 0.0).then(|| {
      let colors = SHEEN.map(|most| white(most * glass.sheen));
      sheet(&|style| style.fading_ground(DOWNWARDS, colors))
   });
   let rim = (glass.rim > 0.0).then(|| sheet(&|style| style.outline(white(RIM * glass.rim))));
   let shine = (glass.shine > 0.0).then(|| shine(inset, round, SHINE * glass.shine));
   for mut layer in [sheen, rim, shine].into_iter().flatten().flatten() {
      append_any(div, &mut layer);
   }
}

fn shine([top, right, _, left]: [f32; 4], round: f32, strength: f32) -> Option<RawElement> {
   let half = |from: f32, colors: [f32; 2]| {
      piece(|style| {
         style.place_at(share_done(from), gpui_px(0.0));
         style.size([share_done(0.5), FULL_WIDTH]);
         style.fading_ground(ACROSS, colors.map(white));
      })
   };
   let mut line = bare_box()?;
   dress_box(&mut line, |style| {
      style.place_at(gpui_px(left + round), gpui_px(top));
      style.length(style.at.inset[1], gpui_px(right + round));
      style.length(style.at.size[1], gpui_px(THIN));
   });
   append_any(&mut line, &mut half(0.0, [0.0, strength])?);
   append_any(&mut line, &mut half(0.5, [strength, 0.0])?);
   box_as_any(line)
}

fn piece(look: impl FnOnce(&Style)) -> Option<RawElement> {
   let mut piece = bare_box()?;
   dress_box(&mut piece, look);
   box_as_any(piece)
}

#[cfg(windows)]
pub fn begin(renderer: usize) {
   if !is_worn() || liquid::look_beside(renderer) {
      return;
   }
   if let Some(lens) = wanted_lens() {
      liquid::begin(
         renderer,
         liquid::Look {
            bend:       lens.bend,
            light:      lens.light,
            saturation: lens.saturation,
            scale:      1.0,
            dim:        lens.dim,
            blur:       lens.blur,
            is_clear:   sight() != Sight::Hidden && can_show_desktop(),
         },
         lens.picture,
      );
   }
}

pub fn is_beside() -> bool {
   #[cfg(windows)]
   return liquid::is_beside();
   #[cfg(not(windows))]
   false
}

#[cfg(windows)]
pub fn end() {
   liquid::end();
}

#[cfg(windows)]
pub fn lay(laid: Laid, scale: f32, size: [f32; 2]) -> bool {
   liquid::lay(laid, scale, size).is_some()
}

#[cfg(windows)]
pub fn take_stale() -> bool {
   liquid::take_stale()
}

#[cfg(not(windows))]
pub fn lay(_: Laid, _: f32, _: [f32; 2]) -> bool {
   false
}

pub fn can_bend() -> bool {
   #[cfg(windows)]
   return liquid::is_possible();
   #[cfg(not(windows))]
   false
}

fn paints() -> bool {
   #[cfg(windows)]
   return liquid::paints();
   #[cfg(not(windows))]
   false
}

fn leave() {
   #[cfg(windows)]
   liquid::leave();
}

#[cfg(not(windows))]
const fn follow(_: Sight) {}

#[cfg(not(windows))]
const fn keep(_: Sight) {}

#[cfg(not(windows))]
const fn can_show_desktop() -> bool {
   false
}

#[cfg(test)]
mod tests {
   use super::Float;

   #[test]
   fn frost_never_reaches_over_a_round_corner() {
      let float = Float {
         place: [100.0, 50.0, 200.0, 120.0],
         round: 13.0,
      };
      let [left, top, wide, tall] = float.inside_corners();
      assert_eq!([left, top, wide, tall], [104.0, 54.0, 192.0, 112.0]);
      let from_middle = 13.0 - (left - 100.0);
      assert!(from_middle.hypot(from_middle) <= 13.0);
   }
}
