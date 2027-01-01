use std::{
   array,
   ops::Range,
};

use phoenix_runtime::Surfaces;

use super::{
   geometry::{
      BOUNDS,
      KIND,
      MASK,
      QUAD_BYTES,
      RADII,
      WIDTHS,
      quads_of_shape,
      radii_in_scale,
      read4,
      size_of_scene,
      slide_of,
      write4,
   },
   windows::{
      BORDER,
      COLOR,
      dims,
      holds,
      one_of,
      page_mark,
      same,
      seen,
      solid,
   },
};
use crate::{
   glass::{
      Float,
      Pane,
   },
   gpui::argb_as_hsla,
};

const OPAQUE: f32 = 0.99;
const OVER_ANOTHER: f32 = 0.98;
const NEARLY_SOLID: f32 = 0.9;
const SMALL_FLOAT: f32 = 72.0;
const CARD: [f32; 4] = [0.0, 0.0, 1.0, 0.09];
const SHEET: [f32; 4] = [0.0, 0.0, 1.0, 0.03];
const SHEET_LEAST: f32 = 0.4;
const FIELD_LEAST: f32 = 36.0;
const FIELD_BESIDE: f32 = 24.0;
const FIELD_SHARE: f32 = 0.92;
const HEAD_FIELD: [f32; 2] = [100.0, 48.0];
const HEAD: f32 = 64.0;
const HEAD_DOWN: f32 = 3.0;
const BAR_LEAST: f32 = 30.0;
const BAR_INSIDE: f32 = 1.0;
const HEAD_COLOR: [f32; 2] = [0.5, 0.03];
const BARE: f32 = 0.02;
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const LEAST_CALL: f32 = 260.0;
const BARE_PAGE: f32 = 0.4;
const FIELD_LOW: f32 = 0.5;
const SHADOW_REACH: f32 = 16.0;
const CARD_WIDTH: f32 = 200.0;
const STRIP: f32 = 0.9;
const MOSTLY: f32 = 0.95;
const WHOLE: f32 = 0.98;
const SLIM_PAGE: f32 = 130.0;
const FILLS_PAGE: f32 = 0.8;
const CONTROL: [f32; 3] = [0.6, 0.55, 0.35];
const SOFT_END: f32 = 26.0;
const LIST_WIDTH: f32 = 420.0;
const LEAST_PANEL: f32 = 40.0;
const MOST_PANEL: f32 = 700.0;

pub(super) struct Room<'a> {
   pub surfaces:  &'a Surfaces,
   pub shadows:   &'a [[f32; 4]],
   pub solids:    [u32; 4],
   pub field:     u32,
   pub panel:     [f32; 2],
   pub scale:     f32,
   pub corners:   f32,
   pub can_frost: bool,
   pub lens:      Option<[f32; 2]>,
   pub slides:    Vec<[f32; 2]>,
}

#[derive(Default)]
pub(super) struct Glazed {
   pub bar:     Option<[f32; 4]>,
   pub edges:   Vec<Range<usize>>,
   pub floats:  Vec<Float>,
   pub is_bare: bool,
   pub is_page: bool,
   pub panel:   Option<f32>,
   pub panes:   Vec<Pane>,
   pub grounds: Vec<Range<usize>>,
   pub covers:  Vec<[f32; 4]>,
   pub dim:     [f32; 4],
   pub size:    [f32; 2],
}

struct Lying {
   bounds:      [f32; 4],
   slide:       usize,
   has_a_field: bool,
}

struct Slab {
   bounds: [f32; 4],
   color:  [f32; 4],
   tint:   [f32; 4],
   place:  [f32; 4],
   round:  f32,
   shares: [f32; 3],
   rimmed: bool,
   fades:  bool,
   framed: bool,
   slide:  usize,
   pieces: Vec<Range<usize>>,
}

#[derive(Default)]
struct Slabs(Vec<Slab>);

impl Slab {
   fn new(quads: &[u8], shape: &Range<usize>) -> Self {
      let first = shape.start * QUAD_BYTES;
      let (bounds, color) = (read4(quads, first + BOUNDS), read4(quads, first + COLOR));
      let mut slab = Self {
         bounds,
         color,
         tint: color,
         place: [0.0; 4],
         round: 0.0,
         shares: [1.0; 3],
         rimmed: false,
         fades: false,
         framed: false,
         slide: slide_of(&quads[first..]),
         pieces: Vec::new(),
      };
      slab.take(quads, shape);
      slab
   }

   fn take(&mut self, quads: &[u8], shape: &Range<usize>) {
      let mut parts = visible_parts(quads, shape, self.bounds);
      if !self.pieces.is_empty() {
         parts.push(self.place);
      }
      self.place = around(&parts).unwrap_or(self.place);
      self.round = self.round.max(largest_round(quads, shape));
      self.pieces.push(shape.clone());
   }

   fn pane(&self, [soft, shadow]: [f32; 2], room: &Room) -> Pane {
      let [round, ..] = radii_in_scale(self.bounds, [self.round; 4], room.corners);
      let [softer, bend, darker] = self.shares;
      Pane {
         place: room.slid(self.place, self.slide),
         round,
         tint: as_rgb(self.tint),
         blur: soft * softer * room.scale,
         lens: bend,
         shadow: shadow * darker,
         fade: if self.fades {
            SOFT_END * room.scale
         } else {
            0.0
         },
         start: [0.0; 2],
         is_framed: self.framed,
      }
   }

   fn inner(&self, room: &Room, size: [f32; 2]) -> [f32; 4] {
      let [x, y, wide, tall] = self.bounds;
      let gap = if y + tall >= size[1] - 1.0 {
         room.half_gap()
      } else {
         0.0
      };
      [
         x + gap,
         y + gap,
         2.0_f32.mul_add(-gap, wide),
         2.0_f32.mul_add(-gap, tall),
      ]
   }

   fn whole(&self, quads: &mut [u8], save: &mut impl FnMut(usize, [f32; 4])) -> Range<usize> {
      let start = self.pieces[0].start;
      let first = start * QUAD_BYTES;
      for (at, value) in [
         (BOUNDS, self.place),
         (MASK, self.place),
         (COLOR, self.tint),
         (RADII, [self.round; 4]),
      ] {
         save(first + at, read4(quads, first + at));
         write4(quads, first + at, value);
      }
      for quad in self.pieces.iter().cloned().flatten().skip(1) {
         paint(quads, &(quad..quad + 1), [0.0; 4], save);
      }
      start..start + 1
   }
}

impl Slabs {
   fn grow(&mut self, quads: &[u8], shape: &Range<usize>) -> bool {
      let first = shape.start * QUAD_BYTES;
      let (bounds, color) = (read4(quads, first + BOUNDS), read4(quads, first + COLOR));
      let known = self
         .0
         .iter_mut()
         .find(|slab| slab.bounds == bounds && same(color, slab.color));
      if let Some(slab) = known {
         slab.take(quads, shape);
         return true;
      }
      false
   }

   fn finish(
      self,
      quads: &mut [u8],
      room: &Room,
      glazed: &mut Glazed,
      save: &mut impl FnMut(usize, [f32; 4]),
   ) {
      for slab in self.0 {
         if let Some(lens) = room.lens {
            for shape in &slab.pieces {
               paint(quads, shape, [0.0; 4], save);
            }
            glazed.panes.push(slab.pane(lens, room));
         } else {
            let shape = slab.whole(quads, save);
            if slab.rimmed {
               glazed.edges.push(shape);
            }
         }
      }
   }
}

fn largest_round(quads: &[u8], shape: &Range<usize>) -> f32 {
   shape
      .clone()
      .flat_map(|quad| read4(quads, quad * QUAD_BYTES + RADII))
      .fold(0.0, f32::max)
}

struct Floating {
   bounds:  [f32; 4],
   color:   [f32; 4],
   alpha:   f32,
   painted: Vec<[f32; 4]>,
   sheets:  Vec<[f32; 4]>,
}

impl Floating {
   fn covers(&self, [x, y, wide, tall]: [f32; 4]) -> bool {
      let under = self
         .painted
         .iter()
         .map(|[left, top, w, h]| {
            let across = (x + wide).min(left + w) - x.max(*left);
            let down = (y + tall).min(top + h) - y.max(*top);
            across.max(0.0) * down.max(0.0)
         })
         .sum::<f32>();
      under >= wide * tall * MOSTLY
   }

   fn hold(
      &mut self,
      quads: &mut [u8],
      shape: &Range<usize>,
      color: [f32; 4],
      save: &mut impl FnMut(usize, [f32; 4]),
   ) {
      if !same(color, self.color) {
         return;
      }
      let bounds = read4(quads, shape.start * QUAD_BYTES + BOUNDS);
      if self.sheets.iter().any(|sheet| holds(*sheet, bounds)) {
         paint(quads, shape, CARD, save);
         return;
      }
      let parts = visible_parts(quads, shape, bounds);
      let is_covered = parts.iter().all(|part| self.covers(*part));
      let alpha = if is_covered { 0.0 } else { self.alpha };
      paint(quads, shape, [color[0], color[1], color[2], alpha], save);
      if !is_covered {
         self.painted.extend(parts);
      }
   }

   fn spread(
      &mut self,
      quads: &mut [u8],
      shape: &Range<usize>,
      bounds: [f32; 4],
      save: &mut impl FnMut(usize, [f32; 4]),
   ) {
      let [_, _, wide, tall] = self.bounds;
      if self.sheets.iter().any(|sheet| holds(*sheet, bounds)) {
         paint(quads, shape, [SHEET[0], SHEET[1], SHEET[2], 0.0], save);
      } else if bounds[2] * bounds[3] >= wide * tall * SHEET_LEAST {
         paint(quads, shape, SHEET, save);
         self.sheets.push(bounds);
      }
   }
}

fn visible_parts(quads: &[u8], shape: &Range<usize>, bounds: [f32; 4]) -> Vec<[f32; 4]> {
   shape
      .clone()
      .map(|quad| seen(bounds, read4(quads, quad * QUAD_BYTES + MASK)))
      .filter(|[_, _, wide, tall]| *wide > 0.0 && *tall > 0.0)
      .collect()
}

fn overlap([x, y, w, h]: [f32; 4], [left, top, wide, tall]: [f32; 4]) -> bool {
   x < left + wide && left < x + w && y < top + tall && top < y + h
}

fn floats_over([left, top, wide, tall]: [f32; 4], [x, y, w, h]: [f32; 4], scale: f32) -> bool {
   let reach = SHADOW_REACH * scale;
   (wide - w).abs() <= reach
      && (tall - h).abs() <= reach
      && (left + wide / 2.0 - x - w / 2.0).abs() <= reach
      && (top + tall / 2.0 - y - h / 2.0).abs() <= reach
}

fn about(one: f32, two: f32) -> bool {
   (one - two).abs() <= 1.5
}

fn alpha_of(argb: u32) -> f32 {
   f32::from(argb.to_be_bytes()[0]) / 255.0
}

impl Room<'_> {
   fn floats(&self, bounds: [f32; 4]) -> bool {
      self
         .shadows
         .iter()
         .any(|shadow| floats_over(*shadow, bounds, self.scale))
   }

   fn appears(&self, bounds: [f32; 4], color: [f32; 4], solids: &[Option<[f32; 4]>]) -> bool {
      (BARE..OPAQUE).contains(&color[3])
         && one_of(solids, with_alpha(color, 1.0))
         && self.floats(bounds)
   }

   fn is_part_of_card(&self, [x, y, wide, tall]: [f32; 4]) -> bool {
      let reach = SHADOW_REACH * self.scale;
      wide >= CARD_WIDTH * self.scale
         && self.shadows.iter().any(|[left, top, w, h]| {
            about(wide, *w) && about(x, *left) && y >= top - reach && y + tall <= top + h + reach
         })
   }

   fn shows_frost(&self, [_, _, _, tall]: [f32; 4], color: u32) -> bool {
      tall >= SMALL_FLOAT * self.scale && alpha_of(color) < NEARLY_SOLID
   }

   fn is_at_panel(&self, [x, y, wide, tall]: [f32; 4], [_, bottom]: [f32; 2]) -> bool {
      let [margin, panel_wide] = self.panel.map(|side| side * self.scale);
      about(x, margin)
         && about(wide, panel_wide)
         && about(y + tall, bottom - margin)
         && (LEAST_PANEL..=MOST_PANEL).contains(&(tall / self.scale))
   }

   fn is_foreign(&self, quads: &[u8], shape: &Range<usize>) -> bool {
      let round = shape
         .clone()
         .map(|quad| read4(quads, quad * QUAD_BYTES + RADII)[0])
         .fold(0.0, f32::max);
      !about(round, self.surfaces.round * self.scale)
   }

   fn is_panel(&self, bounds: [f32; 4], size: [f32; 2]) -> bool {
      self.surfaces.panel != 0 && self.is_at_panel(bounds, size)
   }

   fn is_bare_page(&self, bounds: [f32; 4], color: [f32; 4], size: [f32; 2]) -> bool {
      let [x, y, wide, tall] = bounds;
      self.surfaces.chat >> 24 > 0
         && color[3] < BARE
         && x > size[0] * (1.0 - WHOLE)
         && wide >= size[0] * BARE_PAGE
         && x + wide >= size[0] - self.half_gap() - 1.0
         && y + tall >= size[1] - self.half_gap() - 1.0
   }

   fn is_call(&self, bounds: [f32; 4], color: [f32; 4], size: [f32; 2]) -> bool {
      let [x, y, wide, tall] = bounds;
      let room_below = size[1] - y - tall;
      self.surfaces.chat >> 24 > 0
         && same(color, BLACK)
         && x > size[0] * (1.0 - WHOLE)
         && y < 2.0 * HEAD * self.scale
         && room_below <= self.half_gap() + 1.0
         && room_below.max(0.0).mul_add(2.0, wide) >= LEAST_CALL * self.scale
   }

   fn frames(&self, outer: [f32; 4], inner: [f32; 4]) -> bool {
      let most = 2.0 * self.scale;
      holds(outer, inner) && outer[2] - inner[2] <= most && outer[3] - inner[3] <= most
   }

   fn is_head_of(&self, ground: &Slab, bounds: [f32; 4], color: [f32; 4]) -> bool {
      let [x, y, wide, tall] = bounds;
      let [left, top, page_wide, _] = ground.bounds;
      same(with_alpha(color, 1.0), with_alpha(ground.color, 1.0))
         && about(x, left)
         && about(wide, page_wide)
         && y - top <= HEAD_DOWN * self.scale
         && tall <= HEAD * self.scale
   }

   fn is_bar_of(&self, page: &Lying, [x, y, wide, tall]: [f32; 4]) -> bool {
      let [left, top, page_wide, _] = page.bounds;
      page.has_a_field
         && about(x, left)
         && wide >= page_wide * STRIP
         && (BAR_LEAST * self.scale..=HEAD * self.scale).contains(&tall)
         && (0.0..=HEAD * self.scale).contains(&(y - top))
   }

   fn slid(&self, [x, y, wide, tall]: [f32; 4], slide: usize) -> [f32; 4] {
      let [right, down] = self.slides.get(slide).copied().unwrap_or_default();
      [x + right, y + down, wide, tall]
   }

   fn half_gap(&self) -> f32 {
      self.surfaces.gap * self.scale / 2.0
   }

   fn is_head_field(&self, [_, y, wide, tall]: [f32; 4]) -> bool {
      let [least_wide, most_tall] = HEAD_FIELD.map(|side| side * self.scale);
      y < 2.0 * HEAD * self.scale && wide >= least_wide && tall <= most_tall
   }

   fn is_cut_by(&self, [left, top, page_wide, _]: [f32; 4], [x, y, wide, tall]: [f32; 4]) -> bool {
      let margin = 2.0 * self.scale;
      let is_in_head = y >= top && y + tall <= HEAD.mul_add(self.scale, top);
      let is_beside = x >= left + page_wide || x + wide <= left;
      let is_at_side = x < left + margin || x + wide > left + page_wide - margin;
      is_in_head && is_at_side && !is_beside
   }

   fn is_field(&self, [x, y, wide, tall]: [f32; 4], color: [f32; 4], page: &Lying) -> bool {
      let [left, top, page_wide, page_tall] = page.bounds;
      page.has_a_field
         && same(color, argb_as_hsla(self.field))
         && tall >= FIELD_LEAST * self.scale
         && (page_wide - wide <= FIELD_BESIDE * self.scale || wide >= page_wide * FIELD_SHARE)
         && x >= left
         && y >= page_tall.mul_add(FIELD_LOW, top)
   }
}

fn laid_over(below: [f32; 4], [red, green, blue, alpha]: [f32; 4]) -> [f32; 4] {
   let over = [red * alpha, green * alpha, blue * alpha, alpha];
   array::from_fn(|at| (1.0 - alpha).mul_add(below[at], over[at]))
}

fn as_rgb([hue, saturation, light, alpha]: [f32; 4]) -> [f32; 4] {
   let reach = saturation * light.min(1.0 - light);
   let side = |from: f32| {
      let turn = hue.mul_add(12.0, from) % 12.0;
      reach.mul_add(-(turn - 3.0).min(9.0 - turn).clamp(-1.0, 1.0), light)
   };
   [side(0.0), side(8.0), side(4.0), alpha]
}

fn around(parts: &[[f32; 4]]) -> Option<[f32; 4]> {
   parts
      .iter()
      .copied()
      .reduce(|[x, y, wide, tall], [left, top, w, h]| {
         let [from_x, from_y] = [x.min(left), y.min(top)];
         [
            from_x,
            from_y,
            (x + wide).max(left + w) - from_x,
            (y + tall).max(top + h) - from_y,
         ]
      })
}

fn end_in_view(
   quads: &mut [u8],
   shape: &Range<usize>,
   bounds: [f32; 4],
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   let Some(view) = around(&visible_parts(quads, shape, bounds)) else {
      return;
   };
   if about(view[3], bounds[3]) {
      return;
   }
   let round = shape
      .clone()
      .map(|quad| read4(quads, quad * QUAD_BYTES + RADII)[0])
      .fold(0.0, f32::max)
      .min(view[2].min(view[3]) / 2.0);
   reshape(quads, shape, view, [round; 4], save);
}

fn reshape(
   quads: &mut [u8],
   shape: &Range<usize>,
   view: [f32; 4],
   radii: [f32; 4],
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   let first = shape.start * QUAD_BYTES;
   for (at, value) in [(BOUNDS, view), (MASK, view), (RADII, radii)] {
      save(first + at, read4(quads, first + at));
      write4(quads, first + at, value);
   }
   for quad in shape.clone().skip(1) {
      let place = quad * QUAD_BYTES + COLOR;
      save(place, read4(quads, place));
      write4(quads, place, [0.0; 4]);
   }
}

const fn with_alpha([hue, saturation, light, _]: [f32; 4], alpha: f32) -> [f32; 4] {
   [hue, saturation, light, alpha]
}

fn paint(
   quads: &mut [u8],
   shape: &Range<usize>,
   color: [f32; 4],
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   for quad in shape.clone() {
      let place = quad * QUAD_BYTES + COLOR;
      save(place, read4(quads, place));
      write4(quads, place, color);
   }
}

fn hide_edge(quads: &mut [u8], shape: &Range<usize>, save: &mut impl FnMut(usize, [f32; 4])) {
   for quad in shape.clone() {
      let place = quad * QUAD_BYTES + BORDER;
      let color = read4(quads, place);
      save(place, color);
      write4(quads, place, [color[0], color[1], color[2], 0.0]);
   }
}

pub(super) fn glaze(
   quads: &mut [u8],
   room: &Room,
   save: &mut impl FnMut(usize, [f32; 4]),
) -> Glazed {
   let surfaces = room.surfaces;
   let own = [
      surfaces.servers,
      surfaces.channels,
      surfaces.chat,
      page_mark(surfaces.chat),
      surfaces.members,
   ]
   .map(|color| (color >> 24 > 0).then(|| argb_as_hsla(color)));
   let solids = solid(room.solids);
   let [menus, windows, profile] = [surfaces.menus, surfaces.windows, surfaces.profile];
   let profile_color = argb_as_hsla(profile | 0xFF00_0000);
   let size = size_of_scene(quads);
   let mut glazed = Glazed::default();
   let mut pages: Vec<Lying> = Vec::new();
   let mut floats: Vec<Floating> = Vec::new();
   let own_field = argb_as_hsla(room.field);
   let mut field: Option<[f32; 4]> = None;
   let mut panel: Option<[f32; 4]> = None;
   let mut dimmed = false;
   let mut grounds: Vec<Range<usize>> = Vec::new();
   let mut slabs = Slabs::default();
   let mut head_fields: Vec<(Range<usize>, [f32; 4])> = Vec::new();
   let mut bare: Option<Slab> = None;
   let mut is_call = false;
   let mut behind: Option<[f32; 4]> = None;
   let mut on_bare: Vec<Range<usize>> = Vec::new();
   let mut head_of_bare: Option<(Range<usize>, f32)> = None;
   let mut at = 0;
   while at * QUAD_BYTES < quads.len() {
      let count = quads_of_shape(&quads[at * QUAD_BYTES..]);
      let shape = at..at + count;
      at = shape.end;
      let first = &quads[shape.start * QUAD_BYTES..];
      if first[KIND..KIND + 4] != [0; 4] {
         continue;
      }
      let (bounds, color) = (read4(first, BOUNDS), read4(first, COLOR));
      if color[3] < OPAQUE && floats.is_empty() && room.is_head_field(bounds) {
         head_fields.push((shape.clone(), bounds));
      }
      if color[3] <= 0.0 {
         if room.is_at_panel(bounds, size) && room.is_foreign(quads, &shape) {
            hide_edge(quads, &shape, save);
         }
         continue;
      }
      let is_ground = !glazed.is_page
         && floats.is_empty()
         && bounds[2] >= size[0] * WHOLE
         && bounds[3] >= size[1] * WHOLE;
      if is_ground {
         grounds.push(shape.clone());
      }
      if room.appears(bounds, color, &solids) {
         glazed.covers.push(bounds);
      }
      let on = floats.iter().rposition(|float| holds(float.bounds, bounds));
      let is_solid = color[3] >= OPAQUE;
      if is_solid && on.is_none() && room.is_part_of_card(bounds) {
         glazed.covers.push(bounds);
      }
      let is_known = one_of(&solids, color) || same(color, profile_color);
      if is_solid && is_known && room.floats(bounds) {
         let kind = if same(color, profile_color) && profile != menus {
            profile
         } else if dimmed && floats.is_empty() {
            windows
         } else {
            menus
         };
         let covers_another = floats.iter().any(|float| overlap(float.bounds, bounds));
         let frosts = room.can_frost && !covers_another && room.shows_frost(bounds, kind);
         let alpha = if frosts {
            alpha_of(kind)
         } else {
            alpha_of(kind).max(OVER_ANOTHER)
         };
         let painted = visible_parts(quads, &shape, bounds);
         paint(quads, &shape, [color[0], color[1], color[2], alpha], save);
         if frosts {
            let radii = shape
               .clone()
               .map(|quad| read4(quads, quad * QUAD_BYTES + RADII)[0])
               .fold(0.0, f32::max);
            let [round, ..] = radii_in_scale(bounds, [radii; 4], room.corners);
            glazed.floats.push(Float {
               place: bounds.map(|side| side / room.scale),
               round: round / room.scale,
            });
         }
         glazed.edges.push(shape);
         floats.push(Floating {
            bounds,
            color,
            alpha,
            painted,
            sheets: Vec::new(),
         });
         continue;
      }
      if let Some(on) = on {
         if is_solid {
            floats[on].hold(quads, &shape, color, save);
         } else if same(color, own_field) {
            floats[on].spread(quads, &shape, bounds, save);
         }
         continue;
      }
      if dims(bounds, color, size) && !same(color, argb_as_hsla(surfaces.frame)) {
         dimmed = true;
         glazed.dim = laid_over(glazed.dim, as_rgb(color));
         continue;
      }
      if dimmed {
         continue;
      }
      if slabs.grow(quads, &shape) {
         continue;
      }
      if one_of(&own, color) && !pages.iter().any(|page| holds(page.bounds, bounds)) {
         glazed.is_page = true;
         let is_plain = same(color, argb_as_hsla(page_mark(surfaces.chat)));
         slabs.0.push(Slab {
            fades: is_plain || bounds[2] <= LIST_WIDTH * room.scale,
            ..Slab::new(quads, &shape)
         });
         pages.push(Lying {
            bounds,
            slide: slide_of(&quads[shape.start * QUAD_BYTES..]),
            has_a_field: !is_plain,
         });
         continue;
      }
      if panel.is_none() && room.is_panel(bounds, size) {
         slabs.0.push(Slab {
            tint: argb_as_hsla(surfaces.panel),
            round: surfaces.round * room.scale,
            ..Slab::new(quads, &shape)
         });
         panel = Some(bounds);
         glazed.panel = Some(bounds[3] / room.scale);
         continue;
      }
      if is_solid && is_known && panel.is_some_and(|panel| holds(panel, bounds)) {
         let is_strip = panel.is_some_and(|panel| bounds[2] >= panel[2] * STRIP);
         let shade = if is_strip {
            [color[0], color[1], color[2], 0.0]
         } else {
            CARD
         };
         paint(quads, &shape, shade, save);
         continue;
      }
      let visible = shape
         .clone()
         .map(|quad| seen(bounds, read4(quads, quad * QUAD_BYTES + MASK)))
         .find(|[_, _, wide, tall]| *wide > 0.0 && *tall > 0.0)
         .unwrap_or(bounds);
      if color[3] < BARE && behind.is_none_or(|behind| !room.frames(behind, bounds)) {
         behind = Some(bounds);
      }
      if room.is_call(bounds, color, size) {
         is_call = true;
         if bare.is_some() {
            paint(quads, &shape, [0.0; 4], save);
         } else {
            let slab = Slab::new(quads, &shape);
            bare = Some(Slab {
               bounds: behind
                  .filter(|behind| room.frames(*behind, bounds))
                  .unwrap_or(bounds),
               ..slab
            });
         }
         continue;
      }
      if room.is_bare_page(bounds, color, size) {
         bare.get_or_insert_with(|| Slab::new(quads, &shape));
         continue;
      }
      if let Some(ground) = bare
         .as_ref()
         .filter(|ground| room.is_head_of(ground, bounds, color))
      {
         head_of_bare = Some((shape, (color[3] / ground.color[3]).min(1.0)));
         continue;
      }
      let Some(page) = pages.iter().rfind(|page| holds(page.bounds, visible)) else {
         if is_solid && one_of(&solids, color) {
            on_bare.push(shape);
         }
         continue;
      };
      if let Some(outer) = field.filter(|outer| holds(*outer, bounds)) {
         let is_as_wide = about(outer[2], 2.0_f32.mul_add(room.scale, bounds[2]));
         if is_as_wide && (same(color, own_field) || is_solid && is_known) {
            paint(quads, &shape, [color[0], color[1], color[2], 0.0], save);
            continue;
         }
      }
      if room.is_bar_of(page, bounds) {
         let is_same_bar = glazed.bar.is_some_and(|bar| overlap(bar, bounds));
         if is_same_bar {
            paint(quads, &shape, [color[0], color[1], color[2], 0.0], save);
            continue;
         }
         if is_solid {
            let inside = BAR_INSIDE * room.scale;
            let [left, _, page_wide, _] = page.bounds;
            let view = [
               left + room.half_gap(),
               bounds[1] + inside,
               2.0_f32.mul_add(-room.half_gap(), page_wide),
               2.0_f32.mul_add(-inside, bounds[3]),
            ];
            let round = (surfaces.round * room.scale).min(view[3] / 2.0);
            let tint = with_alpha(argb_as_hsla(menus), OVER_ANOTHER);
            paint(quads, &shape, tint, save);
            reshape(quads, &shape, view, [round; 4], save);
            glazed.edges.push(shape);
            glazed.bar = Some(bounds);
            continue;
         }
      }
      if room.is_field(bounds, color, page) {
         field = Some(bounds);
         slabs.0.push(Slab {
            round: surfaces.round * room.scale,
            shares: CONTROL,
            rimmed: true,
            ..Slab::new(quads, &shape)
         });
         continue;
      }
      let [_, _, page_wide, page_tall] = page.bounds;
      if same(color, own_field)
         && about(bounds[2], page_wide)
         && bounds[3] >= page_tall * FILLS_PAGE
      {
         paint(quads, &shape, [color[0], color[1], color[2], 0.0], save);
         hide_edge(quads, &shape, save);
         continue;
      }
      let is_in_bar = page_wide <= SLIM_PAGE * room.scale && page_tall > page_wide;
      if is_solid && one_of(&solids, color) {
         paint(quads, &shape, CARD, save);
      }
      if is_in_bar && bounds[2] >= page_wide * FILLS_PAGE {
         end_in_view(quads, &shape, bounds, save);
      }
   }
   for (shape, bounds) in head_fields {
      let is_cut = pages.iter().any(|page| {
         page.bounds[2] <= LIST_WIDTH * room.scale && room.is_cut_by(page.bounds, bounds)
      });
      if is_cut {
         let color = read4(quads, shape.start * QUAD_BYTES + COLOR);
         paint(quads, &shape, [color[0], color[1], color[2], 0.0], save);
         hide_edge(quads, &shape, save);
      }
   }
   if let Some(slab) = bare
      && glazed.is_page
      && !pages
         .iter()
         .any(|page| overlap(room.slid(page.bounds, page.slide), slab.inner(room, size)))
   {
      let page = slab.inner(room, size);
      glazed.is_bare = true;
      for shape in on_bare {
         let bounds = read4(quads, shape.start * QUAD_BYTES + BOUNDS);
         if overlap(page, bounds) {
            paint(quads, &shape, CARD, save);
         }
      }
      if let Some((shape, shown)) = head_of_bare {
         let [_, y, _, tall] = read4(quads, shape.start * QUAD_BYTES + BOUNDS);
         let rim = room.scale.max(1.0).round();
         let [left, top, wide, _] = page;
         let view = [
            left + rim,
            top + rim,
            rim.mul_add(-2.0, wide),
            y + tall - top - rim,
         ];
         let round = (surfaces.round.mul_add(room.scale, -rim)).clamp(0.0, view[3] / 2.0);
         let [hue, saturation, light, _] = argb_as_hsla(surfaces.chat);
         let tint = [
            hue,
            saturation * HEAD_COLOR[0],
            light + HEAD_COLOR[1],
            OVER_ANOTHER * shown,
         ];
         paint(quads, &shape, tint, save);
         reshape(quads, &shape, view, [round, round, 0.0, 0.0], save);
      }
      slabs.0.push(Slab {
         bounds: page,
         place: page,
         tint: argb_as_hsla(surfaces.chat),
         round: surfaces.round * room.scale,
         fades: !is_call,
         framed: is_call,
         ..slab
      });
   }
   slabs.finish(quads, room, &mut glazed, save);
   glazed.size = size;
   if dimmed {
      for pane in &mut glazed.panes {
         if pane.place[2] > SLIM_PAGE * room.scale {
            pane.fade = 0.0;
            pane.is_framed = false;
         }
      }
   }
   for float in &floats {
      if !glazed.covers.contains(&float.bounds) {
         glazed.covers.push(float.bounds);
      }
   }
   if room.lens.is_some() && glazed.is_page {
      glazed.grounds = grounds;
   }
   glazed
}

pub(super) fn glaze_layer(
   quads: &mut [u8],
   room: &Room,
   save: &mut impl FnMut(usize, [f32; 4]),
) -> Vec<[f32; 4]> {
   let solids = solid(room.solids);
   let mut floats: Vec<Floating> = Vec::new();
   let mut appearing = Vec::new();
   let mut at = 0;
   while at * QUAD_BYTES < quads.len() {
      let shape = at..at + quads_of_shape(&quads[at * QUAD_BYTES..]);
      at = shape.end;
      let first = &quads[shape.start * QUAD_BYTES..];
      let (bounds, color) = (read4(first, BOUNDS), read4(first, COLOR));
      if first[KIND..KIND + 4] != [0; 4] {
         continue;
      }
      if room.appears(bounds, color, &solids) || color[3] >= OPAQUE && room.is_part_of_card(bounds)
      {
         appearing.push(bounds);
      }
      if color[3] < OPAQUE || !one_of(&solids, color) {
         continue;
      }
      if room.floats(bounds) {
         let alpha = alpha_of(room.surfaces.menus).max(OVER_ANOTHER);
         let painted = visible_parts(quads, &shape, bounds);
         paint(quads, &shape, [color[0], color[1], color[2], alpha], save);
         floats.push(Floating {
            bounds,
            color,
            alpha,
            painted,
            sheets: Vec::new(),
         });
      } else if let Some(float) = floats.iter_mut().rfind(|float| holds(float.bounds, bounds)) {
         float.hold(quads, &shape, color, save);
      } else {
         paint(quads, &shape, CARD, save);
      }
   }
   appearing.extend(floats.iter().map(|float| float.bounds));
   appearing
}

pub(super) fn open_grounds(
   quads: &mut [u8],
   grounds: &[Range<usize>],
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   for shape in grounds {
      paint(quads, shape, [0.0; 4], save);
   }
}

pub(super) fn edge(
   quads: &mut [u8],
   shapes: &[Range<usize>],
   strength: f32,
   scale: f32,
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   for shape in shapes {
      for quad in shape.clone() {
         let start = quad * QUAD_BYTES;
         let is_middle = shape.len() > 1 && read4(quads, start + RADII) == [0.0; 4];
         if is_middle {
            continue;
         }
         for (at, value) in [
            (BORDER, [0.0, 0.0, 1.0, strength]),
            (WIDTHS, [scale.max(1.0).round(); 4]),
         ] {
            save(start + at, read4(quads, start + at));
            write4(quads, start + at, value);
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const WINDOW: [f32; 4] = [0.0, 0.0, 1633.0, 931.0];
   const CHAT: [f32; 4] = [455.0, 40.0, 905.0, 883.0];
   const MESSAGE: [f32; 4] = [530.0, 300.0, 430.0, 200.0];
   const MENU: [f32; 4] = [600.0, 320.0, 200.0, 120.0];
   const LOOK: Surfaces = Surfaces {
      gap:      16.0,
      round:    22.0,
      call:     0,
      channels: 0x750B_0D16,
      chat:     0x8A0B_0D16,
      frame:    0x3000_0008,
      members:  0x750B_0D16,
      menus:    0xF51E_1F2B,
      panel:    0x760B_0D16,
      profile:  0xF51E_1F2B,
      servers:  0x750B_0D16,
      windows:  0xF51E_1F2B,
   };
   const RAISED: u32 = 0xFF1E_1F2B;

   fn quad(bounds: [f32; 4], mask: [f32; 4], color: [f32; 4]) -> [u8; QUAD_BYTES] {
      let mut quad = [0; QUAD_BYTES];
      write4(&mut quad, BOUNDS, bounds);
      write4(&mut quad, MASK, mask);
      write4(&mut quad, COLOR, color);
      quad
   }

   fn room(shadows: &[[f32; 4]]) -> Room<'_> {
      Room {
         surfaces: &LOOK,
         shadows,
         solids: [0xFF30_3243, 0xFF30_3243, 0xFF27_2936, RAISED],
         field: 0x1CFF_FFFF,
         panel: [8.0, 431.0],
         scale: 1.0,
         corners: 1.6,
         can_frost: true,
         lens: Some([9.0, 0.3]),
         slides: Vec::new(),
      }
   }

   fn strengths(quads: &[u8]) -> Vec<f32> {
      quads
         .chunks_exact(QUAD_BYTES)
         .map(|quad| read4(quad, COLOR)[3])
         .collect()
   }

   #[test]
   fn the_ground_is_found_while_a_list_reaches_out_of_the_window() {
      let reaches_out = [1382.0, 87.0, 238.0, 942.0];
      let mut quads = [
         quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
         quad(CHAT, WINDOW, argb_as_hsla(LOOK.chat)),
         quad([1390.0, 90.0, 200.0, 40.0], reaches_out, [
            0.1, 0.5, 0.5, 1.0,
         ]),
      ]
      .concat();
      let glazed = glaze(&mut quads, &room(&[]), &mut |_, _| {});
      assert!(glazed.is_page);
      assert_eq!(glazed.size, [1633.0, 931.0]);
      assert_eq!(glazed.grounds, [0..1]);
      open_grounds(&mut quads, &glazed.grounds, &mut |_, _| {});
      assert_eq!(strengths(&quads)[0], 0.0);
   }

   #[test]
   fn cards_in_a_message_are_glass_with_and_without_an_own_layer() {
      let card = quad(MESSAGE, CHAT, argb_as_hsla(RAISED));
      let mut page = [
         quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
         quad(CHAT, WINDOW, argb_as_hsla(LOOK.chat)),
         card,
      ]
      .concat();
      glaze(&mut page, &room(&[]), &mut |_, _| {});
      assert_eq!(strengths(&page)[2], CARD[3]);
      let mut layer = card.to_vec();
      let mut saved = Vec::new();
      glaze_layer(&mut layer, &room(&[]), &mut |at, before| {
         saved.push((at, before));
      });
      assert_eq!(read4(&layer, COLOR), CARD);
      for (at, before) in saved {
         write4(&mut layer, at, before);
      }
      assert_eq!(layer, card);
   }

   #[test]
   fn only_a_clear_menu_is_frosted_and_a_tooltip_stays_solid() {
      const TOOLTIP: [f32; 4] = [68.0, 201.0, 112.0, 36.0];
      let clear = Surfaces {
         menus: 0xB31E_1F2B,
         profile: 0xB31E_1F2B,
         ..LOOK
      };
      let drawn = |surfaces: &Surfaces, bounds: [f32; 4]| {
         let mut quads = [
            quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
            quad(CHAT, WINDOW, argb_as_hsla(LOOK.chat)),
            quad(bounds, WINDOW, argb_as_hsla(RAISED)),
         ]
         .concat();
         let shadows = [bounds];
         let room = Room {
            surfaces,
            ..room(&shadows)
         };
         let glazed = glaze(&mut quads, &room, &mut |_, _| {});
         (strengths(&quads)[2], glazed.floats.len())
      };
      assert_eq!(drawn(&LOOK, TOOLTIP), (OVER_ANOTHER, 0));
      assert_eq!(drawn(&LOOK, MENU), (OVER_ANOTHER, 0));
      assert_eq!(drawn(&clear, TOOLTIP), (OVER_ANOTHER, 0));
      assert_eq!(drawn(&clear, MENU), (alpha_of(clear.menus), 1));
   }

   #[test]
   fn a_menu_in_its_own_layer_stays_readable() {
      let menu = argb_as_hsla(RAISED);
      let row = [604.0, 330.0, 192.0, 30.0];
      let beside = [900.0, 330.0, 50.0, 30.0];
      let mut quads = [
         quad(MENU, WINDOW, menu),
         quad(row, WINDOW, menu),
         quad(beside, WINDOW, menu),
         quad(row, WINDOW, [0.65, 0.8, 0.6, 1.0]),
      ]
      .concat();
      glaze_layer(&mut quads, &room(&[MENU]), &mut |_, _| {});
      assert_eq!(strengths(&quads), [OVER_ANOTHER, 0.0, CARD[3], 1.0]);
   }

   #[test]
   fn the_page_of_a_window_is_one_even_sheet() {
      const SETTINGS: [f32; 4] = [116.0, 72.0, 1400.0, 787.0];
      const PAGE: [f32; 4] = [370.0, 73.0, 1145.0, 785.0];
      const HEADER: [f32; 4] = [370.0, 73.0, 1145.0, 49.0];
      const BUTTON: [f32; 4] = [133.0, 213.0, 220.0, 36.0];
      const TAB: [f32; 4] = [612.0, 355.0, 71.0, 34.0];
      let base = room(&[SETTINGS]);
      let field = argb_as_hsla(base.field);
      let mut quads = [
         quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
         quad(CHAT, WINDOW, argb_as_hsla(LOOK.chat)),
         quad(SETTINGS, WINDOW, argb_as_hsla(RAISED)),
         quad(BUTTON, WINDOW, field),
         quad(PAGE, WINDOW, field),
         quad(HEADER, WINDOW, field),
         quad(TAB, WINDOW, argb_as_hsla(RAISED)),
      ]
      .concat();
      glaze(&mut quads, &base, &mut |_, _| {});
      assert_eq!(strengths(&quads)[3..], [field[3], SHEET[3], 0.0, CARD[3]]);
   }

   #[test]
   fn a_search_field_never_sticks_out_of_the_round_corner() {
      const MEMBERS: [f32; 4] = [1377.0, 40.0, 248.0, 883.0];
      const SEARCH: [f32; 4] = [1381.0, 49.0, 244.0, 32.0];
      const LIST: [f32; 4] = [153.0, 40.0, 275.0, 720.0];
      const PILL: [f32; 4] = [165.0, 49.0, 251.0, 32.0];
      let white = [0.0, 0.0, 1.0, 0.07];
      let mut quads = [
         quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
         quad(SEARCH, WINDOW, white),
         quad(PILL, WINDOW, white),
         quad(MEMBERS, WINDOW, argb_as_hsla(LOOK.members)),
         quad(LIST, WINDOW, argb_as_hsla(LOOK.channels)),
      ]
      .concat();
      glaze(&mut quads, &room(&[]), &mut |_, _| {});
      assert_eq!(strengths(&quads)[1..3], [0.0, white[3]]);
   }

   #[test]
   fn a_page_without_an_own_color_gets_a_pane_too() {
      const LIST: [f32; 4] = [153.0, 40.0, 275.0, 720.0];
      const HUB: [f32; 4] = [436.0, 33.0, 1197.0, 898.0];
      const LEADERBOARD: [f32; 4] = [452.0, 429.0, 761.0, 442.0];
      let ground = [0.65, 0.14, 0.14, 0.004];
      let drawn = |hub: [f32; 4], chat: Option<[f32; 4]>| {
         let mut quads = [
            quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
            quad(LIST, WINDOW, argb_as_hsla(LOOK.channels)),
            quad(hub, WINDOW, ground),
            quad(LEADERBOARD, WINDOW, argb_as_hsla(RAISED)),
         ]
         .concat();
         if let Some(chat) = chat {
            quads.extend(quad(chat, WINDOW, argb_as_hsla(LOOK.chat)));
         }
         let base = room(&[]);
         let clear = Room {
            lens: Some([0.0, 0.0]),
            ..base
         };
         let glazed = glaze(&mut quads, &clear, &mut |_, _| {});
         let places: Vec<_> = glazed.panes.iter().map(|pane| pane.place).collect();
         assert_eq!(glazed.is_bare, chat.is_none());
         (places, strengths(&quads)[3])
      };
      const PAGE: [f32; 4] = [444.0, 41.0, 1181.0, 882.0];
      for hub in [HUB, PAGE] {
         assert_eq!(drawn(hub, None), (vec![LIST, PAGE], CARD[3]));
      }
      assert_eq!(drawn(HUB, Some(CHAT)), (vec![LIST, CHAT], 1.0));
   }

   #[test]
   fn a_call_is_a_pane_while_the_chat_beside_it_slides_in() {
      const LIST: [f32; 4] = [153.0, 40.0, 275.0, 720.0];
      const BESIDE: [f32; 4] = [1184.0, 40.0, 440.0, 883.0];
      let ground = [0.65, 0.14, 0.14, 0.004];
      let drawn = |around: [f32; 4], stage: [f32; 4], slide: Option<[f32; 4]>| {
         let mut quads = [
            quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
            quad(LIST, WINDOW, argb_as_hsla(LOOK.channels)),
            quad(around, WINDOW, ground),
            quad(stage, WINDOW, BLACK),
         ]
         .concat();
         if let Some([right, down, wide, tall]) = slide {
            let seen = [BESIDE[0], BESIDE[1], wide, tall];
            let mut chat = quad(BESIDE, seen, argb_as_hsla(LOOK.chat));
            chat[108] = 1;
            quads.extend(chat);
            assert_eq!(down, 0.0);
            let moving = Room {
               slides: vec![[0.0; 2], [right, down]],
               lens: Some([0.0, 0.0]),
               ..room(&[])
            };
            let glazed = glaze(&mut quads, &moving, &mut |_, _| {});
            assert!(glazed.is_bare);
            assert_eq!(strengths(&quads)[3], 0.0);
            return glazed
               .panes
               .iter()
               .map(|pane| pane.place)
               .collect::<Vec<_>>();
         }
         let still = Room {
            lens: Some([0.0, 0.0]),
            ..room(&[])
         };
         let glazed = glaze(&mut quads, &still, &mut |_, _| {});
         let call = glazed.panes.last().expect("the call has a pane");
         assert!(call.is_framed && call.fade == 0.0);
         assert_eq!(strengths(&quads)[3], 0.0);
         glazed.panes.iter().map(|pane| pane.place).collect()
      };
      const ALONE: [f32; 4] = [444.0, 40.0, 1181.0, 883.0];
      assert_eq!(drawn(ALONE, [444.0, 41.0, 1181.0, 882.0], None), [
         LIST, ALONE
      ]);
      assert_eq!(
         drawn(
            [436.0, 32.0, 1197.0, 899.0],
            [436.0, 33.0, 1197.0, 898.0],
            None
         ),
         [LIST, ALONE]
      );
      let halfway = drawn(
         [444.0, 40.0, 953.0, 883.0],
         [444.0, 41.0, 952.0, 882.0],
         Some([230.0, 0.0, 219.0, 883.0]),
      );
      assert_eq!(halfway, [LIST, [1414.0, 40.0, 219.0, 883.0], [
         444.0, 40.0, 953.0, 883.0
      ]]);
   }

   #[test]
   fn a_call_over_the_whole_window_stays_black() {
      let mut quads = [
         quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
         quad(WINDOW, WINDOW, BLACK),
      ]
      .concat();
      glaze(&mut quads, &room(&[]), &mut |_, _| {});
      assert_eq!(strengths(&quads)[1], 1.0);
   }

   #[test]
   fn a_profile_beside_a_chat_lies_on_one_pane() {
      const BESIDE: [f32; 4] = [1321.0, 40.0, 304.0, 883.0];
      const PROFILE: [f32; 4] = [1321.0, 90.0, 304.0, 833.0];
      const GAME: [f32; 4] = [1339.0, 523.0, 268.0, 60.0];
      let base = room(&[]);
      let own = argb_as_hsla(base.field);
      let mut quads = [
         quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
         quad(BESIDE, WINDOW, argb_as_hsla(LOOK.members)),
         quad(PROFILE, WINDOW, own),
         quad(GAME, WINDOW, own),
      ]
      .concat();
      glaze(&mut quads, &base, &mut |_, _| {});
      assert_eq!(strengths(&quads)[2..], [0.0, own[3]]);
   }

   #[test]
   fn a_profile_card_in_its_own_colors_lies_above_the_rims() {
      const BANNER: [f32; 4] = [65.0, 420.0, 304.0, 105.0];
      const BODY: [f32; 4] = [65.0, 525.0, 304.0, 292.0];
      const SHADE: [f32; 4] = [65.0, 432.0, 304.0, 397.0];
      let pink = [0.9, 0.6, 0.4, 1.0];
      let quads = || {
         [
            quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
            quad(CHAT, WINDOW, argb_as_hsla(LOOK.chat)),
            quad(BANNER, WINDOW, pink),
            quad(BODY, WINDOW, pink),
         ]
         .concat()
      };
      let covers = |shadows: &[[f32; 4]]| {
         let room = room(shadows);
         [
            glaze(&mut quads(), &room, &mut |_, _| {}).covers,
            glaze_layer(&mut quads(), &room, &mut |_, _| {}),
         ]
      };
      assert_eq!(covers(&[SHADE]), [[BANNER, BODY], [BANNER, BODY]]);
      assert_eq!(covers(&[]), [[[0.0; 4]; 0], [[0.0; 4]; 0]]);
      assert_eq!(covers(&[CHAT]), [[[0.0; 4]; 0], [[0.0; 4]; 0]]);
   }

   #[test]
   fn a_tooltip_that_fades_in_already_lies_above_the_rims() {
      const TOOLTIP: [f32; 4] = [68.0, 201.0, 112.0, 36.0];
      let quads = |strength| {
         [
            quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
            quad(CHAT, WINDOW, argb_as_hsla(LOOK.chat)),
            quad(TOOLTIP, WINDOW, with_alpha(argb_as_hsla(RAISED), strength)),
         ]
         .concat()
      };
      for strength in [0.3, 1.0] {
         let (mut main, mut layer) = (quads(strength), quads(strength));
         let above = room(&[TOOLTIP]);
         assert_eq!(glaze(&mut main, &above, &mut |_, _| {}).covers, [TOOLTIP]);
         assert_eq!(glaze_layer(&mut layer, &above, &mut |_, _| {}), [TOOLTIP]);
      }
      let covers = glaze(&mut quads(0.3), &room(&[]), &mut |_, _| {}).covers;
      assert!(covers.is_empty());
   }

   #[test]
   fn a_reply_lies_on_the_same_glass_as_the_message_box() {
      const BOX: [f32; 4] = [460.0, 819.0, 880.0, 96.0];
      const REPLY: [f32; 4] = [461.0, 820.0, 878.0, 38.0];
      const TEXT: [f32; 4] = [461.0, 858.0, 878.0, 56.0];
      const FILE: [f32; 4] = [470.0, 824.0, 120.0, 30.0];
      let base = room(&[]);
      let field = argb_as_hsla(base.field);
      let mut quads = [
         quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
         quad(CHAT, WINDOW, argb_as_hsla(LOOK.chat)),
         quad(BOX, WINDOW, field),
         quad(REPLY, WINDOW, argb_as_hsla(RAISED)),
         quad(TEXT, WINDOW, field),
         quad(FILE, WINDOW, argb_as_hsla(RAISED)),
      ]
      .concat();
      let clear = Room {
         lens: Some([0.0, 0.0]),
         ..base
      };
      let panes = glaze(&mut quads, &clear, &mut |_, _| {}).panes;
      let places: Vec<_> = panes.iter().map(|pane| pane.place).collect();
      assert_eq!(places, [CHAT, BOX]);
      assert_eq!(strengths(&quads)[3..], [0.0, 0.0, CARD[3]]);
   }

   #[test]
   fn behind_a_window_only_the_server_list_still_ends_in_its_pane() {
      const RAIL: [f32; 4] = [8.0, 40.0, 56.0, 777.0];
      const LIST: [f32; 4] = [84.0, 40.0, 267.0, 777.0];
      const DIALOG: [f32; 4] = [941.0, 12.0, 680.0, 818.0];
      let drawn = [
         quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
         quad(RAIL, WINDOW, argb_as_hsla(LOOK.servers)),
         quad(LIST, WINDOW, argb_as_hsla(LOOK.channels)),
      ]
      .concat();
      let fades = |panes: &[Pane]| panes.iter().map(|pane| pane.fade > 0.0).collect::<Vec<_>>();
      let open = glaze(&mut drawn.clone(), &room(&[]), &mut |_, _| {});
      assert_eq!(fades(&open.panes), [true, true]);
      assert_eq!(open.dim, [0.0; 4]);
      let mut quads = [
         drawn,
         quad(WINDOW, WINDOW, [0.0, 0.0, 1.0, 0.25]).to_vec(),
         quad(DIALOG, WINDOW, argb_as_hsla(RAISED)).to_vec(),
      ]
      .concat();
      let behind = glaze(&mut quads, &room(&[DIALOG]), &mut |_, _| {});
      assert_eq!(fades(&behind.panes), [true, false]);
      assert_eq!(behind.dim, [0.25; 4]);
      assert_eq!(behind.covers, [DIALOG]);
   }

   #[test]
   fn the_message_box_is_found_in_a_slim_chat_too() {
      const SLIM: [f32; 4] = [372.0, 40.0, 154.0, 503.0];
      const BOX: [f32; 4] = [380.0, 477.0, 138.0, 58.0];
      let mut quads = [
         quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
         quad(SLIM, WINDOW, argb_as_hsla(LOOK.chat)),
         quad(BOX, WINDOW, argb_as_hsla(room(&[]).field)),
      ]
      .concat();
      let panes = glaze(&mut quads, &room(&[]), &mut |_, _| {}).panes;
      let places: Vec<_> = panes.iter().map(|pane| pane.place).collect();
      assert_eq!(places, [SLIM, BOX]);
   }

   #[test]
   fn the_bar_above_a_post_is_one_round_bar() {
      const BAR: [f32; 4] = [455.0, 89.0, 889.0, 45.0];
      const AGAIN: [f32; 4] = [455.0, 88.0, 889.0, 48.0];
      const MENTION: [f32; 4] = [455.0, 200.0, 889.0, 60.0];
      const DARK: [f32; 4] = [0.667, 0.97, 0.016, 1.0];
      let mut quads = [
         quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
         quad(CHAT, WINDOW, argb_as_hsla(LOOK.chat)),
         quad(BAR, CHAT, DARK),
         quad(AGAIN, CHAT, DARK),
         quad(AGAIN, CHAT, argb_as_hsla(LOOK.chat)),
         quad(MENTION, CHAT, DARK),
      ]
      .concat();
      let glazed = glaze(&mut quads, &room(&[]), &mut |_, _| {});
      assert_eq!(glazed.edges, [2..3]);
      assert_eq!(strengths(&quads)[2..], [OVER_ANOTHER, 0.0, 0.0, 1.0]);
      let bar = 2 * QUAD_BYTES;
      assert_eq!(read4(&quads, bar + BOUNDS), [463.0, 90.0, 889.0, 43.0]);
      assert_eq!(read4(&quads, bar + RADII), [21.5; 4]);
      assert_eq!(glazed.bar, Some(BAR));
   }

   #[test]
   fn cards_of_a_page_without_a_composer_stay_cards() {
      const POST: [f32; 4] = [460.0, 700.0, 880.0, 110.0];
      let drawn = |page: u32| {
         let base = room(&[]);
         let mut quads = [
            quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
            quad(CHAT, WINDOW, argb_as_hsla(page)),
            quad(POST, WINDOW, argb_as_hsla(base.field)),
         ]
         .concat();
         let clear = Room {
            lens: Some([0.0, 0.0]),
            ..base
         };
         let panes = glaze(&mut quads, &clear, &mut |_, _| {}).panes;
         panes
            .iter()
            .map(|pane| (pane.place, pane.fade > 0.0))
            .collect::<Vec<_>>()
      };
      assert_eq!(drawn(LOOK.chat), [(CHAT, false), (POST, false)]);
      assert_eq!(drawn(page_mark(LOOK.chat)), [(CHAT, true)]);
   }

   #[test]
   fn the_head_of_such_a_page_covers_what_scrolls_below_it() {
      const LIST: [f32; 4] = [153.0, 40.0, 275.0, 720.0];
      const PAGE: [f32; 4] = [444.0, 40.0, 1181.0, 883.0];
      const HEADER: [f32; 4] = [444.0, 42.0, 1181.0, 48.0];
      let ground = [0.65, 0.14, 0.14, 0.004];
      let drawn = |header: [f32; 4], shown: f32| {
         let mut quads = [
            quad(WINDOW, WINDOW, [0.6, 0.5, 0.02, 1.0]),
            quad(LIST, WINDOW, argb_as_hsla(LOOK.channels)),
            quad(PAGE, WINDOW, ground),
            quad(header, WINDOW, with_alpha(ground, ground[3] * shown)),
         ]
         .concat();
         glaze(&mut quads, &room(&[]), &mut |_, _| {});
         let last = 3 * QUAD_BYTES;
         (
            strengths(&quads)[3],
            read4(&quads, last + BOUNDS),
            read4(&quads, last + RADII),
         )
      };
      let (strength, place, [left, right, low, lower]) = drawn(HEADER, 1.0);
      assert_eq!(strength, OVER_ANOTHER);
      assert_eq!(place, [445.0, 41.0, 1179.0, 49.0]);
      assert!(left > 0.0 && right > 0.0);
      assert_eq!([low, lower], [0.0, 0.0]);
      assert!((drawn(HEADER, 0.5).0 - OVER_ANOTHER / 2.0).abs() < 0.001);
      assert_eq!(drawn(HEADER, 0.0), (0.0, HEADER, [0.0; 4]));
      let lower = [444.0, 200.0, 1181.0, 48.0];
      assert_eq!(drawn(lower, 1.0).1, lower);
   }
}
