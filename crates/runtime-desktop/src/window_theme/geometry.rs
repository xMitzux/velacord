pub(super) const QUAD_BYTES: usize = 160;

pub(super) const BOUNDS: usize = 8;
pub(super) const MASK: usize = 24;
pub(super) const KIND: usize = 40;
const MARKS: usize = 108;
const BORDER: usize = 112;
pub(super) const RADII: usize = 128;
pub(super) const WIDTHS: usize = 144;
const NUMBER: usize = 4;
const SAME_CORNER: f32 = 0.5;
pub(super) const SLIDE_BYTES: usize = 16;
const AT_REST: [f32; 4] = [1.0, 0.0, 0.0, 0.0];
const FURTHEST: f32 = 100_000.0;

type Quad = [u8; QUAD_BYTES];

pub(super) fn slide_of(quad: &[u8]) -> usize {
   usize::from(u16::from_le_bytes([quad[MARKS], quad[MARKS + 1]]))
}

pub(super) fn are_slides(entries: &[u8]) -> bool {
   let mut entries = entries
      .chunks_exact(SLIDE_BYTES)
      .map(|entry| read4(entry, 0));
   entries.next() == Some(AT_REST)
      && entries.len() > 0
      && entries.all(|[scale, turn, x, y]| {
         (0.05..=8.0).contains(&scale)
            && turn.abs() <= 1.0
            && x.abs() < FURTHEST
            && y.abs() < FURTHEST
      })
}

pub(super) fn slides(entries: &[u8]) -> Vec<[f32; 2]> {
   entries
      .chunks_exact(SLIDE_BYTES)
      .map(|entry| read4(entry, 0))
      .map(|[scale, turn, x, y]| {
         if [scale, turn] == [1.0, 0.0] {
            [x, y]
         } else {
            [0.0; 2]
         }
      })
      .collect()
}

pub(super) fn read4(bytes: &[u8], at: usize) -> [f32; 4] {
   let (numbers, _) = bytes[at..at + 4 * NUMBER].as_chunks::<NUMBER>();
   std::array::from_fn(|side| f32::from_le_bytes(numbers[side]))
}

pub(super) fn size_of_scene(quads: &[u8]) -> [f32; 2] {
   let masks = || quads.chunks_exact(QUAD_BYTES).map(|quad| read4(quad, MASK));
   let whole = masks().find(|[x, y, wide, tall]| {
      x.abs() < SAME_CORNER && y.abs() < SAME_CORNER && *wide > 0.0 && *tall > 0.0
   });
   whole.map_or_else(
      || {
         masks().fold([0.0_f32; 2], |[wide, tall], [x, y, w, h]| {
            [wide.max(x + w), tall.max(y + h)]
         })
      },
      |[_, _, wide, tall]| [wide, tall],
   )
}

pub(super) fn write4(bytes: &mut [u8], at: usize, sides: [f32; 4]) {
   let (numbers, _) = bytes[at..at + 4 * NUMBER].as_chunks_mut::<NUMBER>();
   for (number, side) in numbers.iter_mut().zip(sides) {
      *number = side.to_le_bytes();
   }
}

pub(super) fn radii_in_scale(bounds: [f32; 4], radii: [f32; 4], scale: f32) -> [f32; 4] {
   const LARGEST: f32 = 64.0;
   let sides = [bounds[2], bounds[3]];
   let most = if sides.iter().all(|side| side.is_finite() && *side > 0.0) {
      LARGEST.min(0.5 * sides[0].min(sides[1]))
   } else {
      LARGEST
   };
   radii.map(|radius| {
      let is_corner = 0.5 < radius && radius < 24.0;
      if is_corner {
         (radius * scale).clamp(0.0, most)
      } else {
         radius
      }
   })
}

#[derive(Clone, Copy)]
struct Area {
   from: [f32; 2],
   to:   [f32; 2],
}

impl Area {
   fn read(quad: &Quad, at: usize) -> Option<Self> {
      let [x, y, wide, tall] = read4(quad, at);
      Self {
         from: [x, y],
         to:   [x + wide, y + tall],
      }
      .solid()
   }

   fn sides(self) -> [f32; 4] {
      let [x, y] = self.from;
      [x, y, self.to[0] - x, self.to[1] - y]
   }

   fn is_empty(self) -> bool {
      self.to[0] <= self.from[0] || self.to[1] <= self.from[1]
   }

   fn solid(self) -> Option<Self> {
      let finite = self.sides().iter().all(|side| side.is_finite());
      (finite && !self.is_empty()).then_some(self)
   }

   fn within(self, other: Self) -> Self {
      Self {
         from: pairs(self.from, other.from, f32::max),
         to:   pairs(self.to, other.to, f32::min),
      }
   }

   fn with(self, other: Self) -> Self {
      Self {
         from: pairs(self.from, other.from, f32::min),
         to:   pairs(self.to, other.to, f32::max),
      }
   }

   fn is_about(self, other: Self) -> bool {
      const CLOSE: f32 = 0.001;
      let from = pairs(self.from, other.from, |one, two| (one - two).abs());
      let to = pairs(self.to, other.to, |one, two| (one - two).abs());
      from.iter().chain(&to).all(|distance| *distance <= CLOSE)
   }
}

fn pairs(one: [f32; 2], two: [f32; 2], pick: impl Fn(f32, f32) -> f32) -> [f32; 2] {
   [pick(one[0], two[0]), pick(one[1], two[1])]
}

struct Shape {
   bounds: Area,
   radii:  [f32; 4],
   widths: [f32; 4],
}

impl Shape {
   fn read(quad: &Quad) -> Option<Self> {
      let shape = Self {
         bounds: Area::read(quad, BOUNDS)?,
         radii:  read4(quad, RADII),
         widths: read4(quad, WIDTHS),
      };
      let sound = |sides: &[f32; 4]| sides.iter().all(|side| side.is_finite() && *side >= 0.0);
      (sound(&shape.radii) && sound(&shape.widths)).then_some(shape)
   }

   #[expect(
      clippy::imprecise_flops,
      clippy::suboptimal_flops,
      reason = "GPUI rounds the same way"
   )]
   fn center(&self, radii: [f32; 4]) -> Option<Area> {
      let [_, _, wide, tall] = self.bounds.sides();
      let diagonal = (wide * wide + tall * tall).sqrt();
      let [top, right, bottom, left] = self.widths;
      let [top_left, top_right, bottom_right, bottom_left] = radii;
      let inset = |share: f32, width: f32, corners: [f32; 2]| {
         let [one, two] = corners.map(|radius| width.max(radius - (radius - width) * share));
         one.max(two)
      };
      let (across, down) = (tall / diagonal, wide / diagonal);
      let Area { from, to } = self.bounds;
      Area {
         from: [
            from[0] + inset(across, left, [top_left, bottom_left]) + 1.0,
            from[1] + inset(down, top, [top_left, top_right]) + 1.0,
         ],
         to:   [
            to[0] - inset(across, right, [top_right, bottom_right]) - 1.0,
            to[1] - inset(down, bottom, [bottom_left, bottom_right]) - 1.0,
         ],
      }
      .solid()
   }

   fn parts(&self, center: Area) -> [Area; 5] {
      let Area { from, to } = self.bounds;
      let [above, below] = [center.from[1], center.to[1]];
      let part = |from, to| Area { from, to };
      [
         center,
         part(from, [to[0], above]),
         part([from[0], below], to),
         part([from[0], above], [center.from[0], below]),
         part([center.to[0], above], [to[0], below]),
      ]
   }
}

fn is_filled(quad: &Quad) -> Option<bool> {
   let shows = |at: usize| read4(quad, at)[3] != 0.0;
   let [kind, ..] = quad[KIND..].as_chunks::<NUMBER>().0 else {
      return None;
   };
   match u32::from_le_bytes(*kind) {
      1 => Some(shows(68) || shows(88)),
      0 | 2 | 3 => Some(shows(48)),
      _ => None,
   }
}

fn paint_of(quad: &Quad) -> [&[u8]; 2] {
   [&quad[KIND..MARKS], &quad[BORDER..RADII]]
}

fn same_look(one: &Quad, two: &Quad) -> bool {
   one[..MASK] == two[..MASK] && paint_of(one) == paint_of(two)
}

fn shown_parts(
   parts: &[Area; 5],
   clip: Area,
   filled: bool,
) -> impl Iterator<Item = (usize, Area)> + Clone {
   parts
      .iter()
      .enumerate()
      .skip(usize::from(!filled))
      .map(move |(part, area)| (part, area.within(clip)))
      .filter(|(_, area)| !area.is_empty())
}

struct Split {
   masks: [Area; 5],
   count: usize,
}

impl Split {
   fn of(quads: &[Quad], scale: f32) -> Option<Self> {
      let first = quads.first()?;
      let with_center = first[RADII..].iter().all(|&byte| byte == 0);
      let model = quads.get(usize::from(with_center))?;
      if !same_look(first, model) {
         return None;
      }
      let shape = Shape::read(model)?;
      let larger = radii_in_scale(read4(model, BOUNDS), shape.radii, scale);
      if !larger.iter().zip(shape.radii).any(|(new, old)| *new > old) {
         return None;
      }
      let before = shape.center(shape.radii)?;
      let filled = is_filled(model)?;
      let after = shape.center(larger)?;

      let mut masks = [shape.bounds; 5];
      let mut most = 0;
      for (index, quad) in quads.iter().take(masks.len()).enumerate() {
         let is_center = with_center && index == 0;
         let belongs = same_look(quad, model) && (is_center || quad[RADII..] == model[RADII..]);
         let mask = Area::read(quad, MASK).filter(|_| belongs);
         let Some(mask) = mask.filter(|mask| mask.within(shape.bounds).is_about(*mask)) else {
            break;
         };
         masks[index] = mask;
         most += 1;
      }

      let (old, new) = (shape.parts(before), shape.parts(after));
      for count in (2..=most).rev() {
         let clip = masks[..count]
            .iter()
            .fold(masks[0], |clip, mask| clip.with(*mask));
         if count == 2 && !filled && !clip.within(before).is_empty() {
            continue;
         }
         let shown = shown_parts(&old, clip, filled);
         let place_of = |(part, area): (usize, Area)| {
            masks[..count].iter().enumerate().position(|(index, mask)| {
               (part == 0) == (with_center && index == 0) && area.is_about(*mask)
            })
         };
         let places: Vec<_> = shown.clone().map_while(place_of).collect();
         if places.len() == count && shown.clone().count() == count {
            let moved = shown_parts(&new, clip, filled);
            let numbers = |(part, _)| part;
            if !moved.clone().map(numbers).eq(shown.map(numbers)) {
               return None;
            }
            for (place, (_, area)) in places.into_iter().zip(moved) {
               masks[place] = area;
            }
            return Some(Self { masks, count });
         }
      }
      None
   }
}

fn look_of(quad: &Quad) -> u64 {
   const TURN: u64 = 0x9E37_79B9_7F4A_7C15;
   let [ground, border] = paint_of(quad);
   [&quad[BOUNDS..MASK], ground, border]
      .into_iter()
      .flat_map(|part| part.as_chunks::<NUMBER>().0)
      .fold(TURN, |look, part| {
         (look.rotate_left(23) ^ u64::from(u32::from_le_bytes(*part))).wrapping_mul(TURN)
      })
}

fn mend_scattered(
   quads: &mut [Quad],
   scale: f32,
   round: Vec<usize>,
   plain: &[usize],
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   let mut parts: Vec<_> = round
      .into_iter()
      .map(|at| (look_of(&quads[at]), true, at))
      .collect();
   parts.sort_unstable();
   let centers: Vec<_> = plain
      .iter()
      .map(|at| (look_of(&quads[*at]), false, *at))
      .filter(|(look, ..)| parts.binary_search_by_key(look, |part| part.0).is_ok())
      .collect();
   parts.extend(centers);
   parts.sort_unstable();
   for shape in parts.chunk_by(|one, two| one.0 == two.0) {
      let together: Vec<Quad> = shape
         .iter()
         .map(|(.., at)| {
            let mut quad = quads[*at];
            quad[..BOUNDS].fill(0);
            quad
         })
         .collect();
      let Some(split) = Split::of(&together, scale).filter(|split| split.count == shape.len())
      else {
         continue;
      };
      for (mask, (.., at)) in split.masks.iter().zip(shape) {
         save(at * QUAD_BYTES + MASK, read4(&quads[*at], MASK));
         write4(&mut quads[*at], MASK, mask.sides());
      }
   }
}

pub(super) fn mend_quads(quads: &mut [u8], scale: f32, mut save: impl FnMut(usize, [f32; 4])) {
   let (quads, _) = quads.as_chunks_mut::<QUAD_BYTES>();
   let (mut round, mut plain) = (Vec::new(), Vec::new());
   let mut at = 0;
   while at < quads.len() {
      let Some(split) = Split::of(&quads[at..], scale) else {
         let is_plain = quads[at][RADII..].iter().all(|byte| *byte == 0);
         if is_plain { &mut plain } else { &mut round }.push(at);
         at += 1;
         continue;
      };
      for mask in &split.masks[..split.count] {
         save(at * QUAD_BYTES + MASK, read4(&quads[at], MASK));
         write4(&mut quads[at], MASK, mask.sides());
         at += 1;
      }
   }
   if !round.is_empty() {
      mend_scattered(quads, scale, round, &plain, &mut save);
   }
}

pub(super) fn quads_of_shape(quads: &[u8]) -> usize {
   const MOST: usize = 5;
   let (quads, _) = quads.as_chunks::<QUAD_BYTES>();
   let Some(first) = quads.first() else {
      return 1;
   };
   quads
      .iter()
      .take(MOST)
      .take_while(|quad| same_look(first, quad))
      .count()
      .max(1)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_sliding_part_is_found_by_its_number() {
      let listed = |entries: &[[f32; 4]]| {
         let mut bytes = vec![0; entries.len() * SLIDE_BYTES];
         for (entry, values) in bytes.chunks_exact_mut(SLIDE_BYTES).zip(entries) {
            write4(entry, 0, *values);
         }
         bytes
      };
      let moved = listed(&[AT_REST, [1.0, 0.0, 206.0, 0.0], [0.5, 0.0, 9.0, 9.0]]);
      assert!(are_slides(&moved));
      assert_eq!(slides(&moved), [[0.0; 2], [206.0, 0.0], [0.0; 2]]);
      assert!(!are_slides(&listed(&[AT_REST])));
      assert!(!are_slides(&listed(&[[2.0, 0.0, 0.0, 0.0], AT_REST])));
      assert!(!are_slides(&listed(&[AT_REST, [1.0, 0.0, f32::NAN, 0.0]])));
      let mut quad = [0; QUAD_BYTES];
      quad[MARKS] = 3;
      quad[MARKS + 2] = 7;
      assert_eq!(slide_of(&quad), 3);
   }

   #[test]
   fn a_window_is_as_large_as_its_ground() {
      let masked = |masks: &[[f32; 4]]| {
         let mut quads = vec![0; masks.len() * QUAD_BYTES];
         for (quad, mask) in quads.chunks_exact_mut(QUAD_BYTES).zip(masks) {
            write4(quad, MASK, *mask);
         }
         size_of_scene(&quads)
      };
      let whole = [0.0, 0.0, 1633.0, 931.0];
      let sticks_out = [1382.0, 87.0, 300.0, 942.0];
      assert_eq!(masked(&[whole, sticks_out]), [1633.0, 931.0]);
      assert_eq!(masked(&[sticks_out, whole]), [1633.0, 931.0]);
      assert_eq!(masked(&[sticks_out]), [1682.0, 1029.0]);
      assert_eq!(masked(&[[0.0; 4], whole]), [1633.0, 931.0]);
      assert_eq!(masked(&[]), [0.0; 2]);
   }

   #[test]
   fn only_real_corners_grow_and_never_past_half_a_side() {
      let card = [0.0, 0.0, 100.0, 80.0];
      let radii = [0.5, 0.0, 24.0, 8.0];
      assert_eq!(radii_in_scale(card, radii, 2.0), [0.5, 0.0, 24.0, 16.0]);
      assert_eq!(
         radii_in_scale([0.0, 0.0, 10.0, 30.0], [8.0; 4], 2.0),
         [5.0; 4]
      );
      for unknown in [[0.0; 4], [0.0, 0.0, f32::NAN, 9.0], [0.0, 0.0, 9.0, -1.0]] {
         assert_eq!(radii_in_scale(unknown, [20.0; 4], 2.0), [40.0; 4]);
         assert_eq!(radii_in_scale(unknown, [20.0; 4], 4.0), [64.0; 4]);
      }
   }

   #[test]
   fn an_area_without_a_size_is_none() {
      let to = |to| {
         Area {
            from: [2.0, 2.0],
            to,
         }
         .solid()
      };
      assert!(to([3.0, 3.0]).is_some());
      for odd in [[2.0, 3.0], [3.0, 1.0], [f32::NAN, 3.0], [
         3.0,
         f32::INFINITY,
      ]] {
         assert!(to(odd).is_none(), "{odd:?}");
      }
   }

   #[test]
   fn a_wide_border_keeps_the_center_inside_it() {
      let shape = Shape {
         bounds: Area {
            from: [0.0, 0.0],
            to:   [100.0, 100.0],
         },
         radii:  [0.0; 4],
         widths: [4.0; 4],
      };
      let inside = Area {
         from: [5.0, 5.0],
         to:   [95.0, 95.0],
      };
      assert!(shape.center([0.0; 4]).expect("a center").is_about(inside));
   }

   fn parts_of(shape: &Shape, is_filled: bool) -> Vec<Quad> {
      let center = shape.center(shape.radii).expect("a center");
      let parts = shape.parts(center);
      parts
         .iter()
         .enumerate()
         .skip(usize::from(!is_filled))
         .map(|(part, area)| {
            let mut quad: Quad = [0; QUAD_BYTES];
            write4(&mut quad, BOUNDS, shape.bounds.sides());
            write4(&mut quad, MASK, area.sides());
            write4(&mut quad, if is_filled { 48 } else { 112 }, [
               0.0, 0.0, 1.0, 0.2,
            ]);
            if part > 0 {
               write4(&mut quad, RADII, shape.radii);
               write4(&mut quad, WIDTHS, shape.widths);
            }
            quad
         })
         .collect()
   }

   #[test]
   fn a_scattered_shape_grows_like_one_in_a_row() {
      const SCALE: f32 = 1.4;
      let shape = |width: f32| {
         Shape {
            bounds: Area {
               from: [300.0, 40.0],
               to:   [780.0, 910.0],
            },
            radii:  [16.0; 4],
            widths: [width; 4],
         }
      };
      let mut stranger: Quad = [0; QUAD_BYTES];
      write4(&mut stranger, BOUNDS, [310.0, 60.0, 90.0, 30.0]);
      write4(&mut stranger, MASK, [310.0, 60.0, 90.0, 30.0]);
      write4(&mut stranger, RADII, [8.0; 4]);
      for (width, is_filled) in [(0.0, true), (1.0, false)] {
         let row = parts_of(&shape(width), is_filled);
         let mut together = row.concat();
         mend_quads(&mut together, SCALE, |_, _| {});
         assert!(together != row.concat());

         let mut places: Vec<_> = (0..row.len()).rev().collect();
         places.swap(0, 2);
         let scattered: Vec<Quad> = places
            .iter()
            .enumerate()
            .flat_map(|(order, part)| {
               let mut quad = row[*part];
               quad[0] = u8::try_from(order).expect("a small number");
               quad[MARKS + 2] = u8::from(*part == usize::from(is_filled));
               [quad, stranger]
            })
            .collect();
         let before = scattered.concat();
         let mut mended = before.clone();
         let mut saved = Vec::new();
         mend_quads(&mut mended, SCALE, |at, sides| saved.push((at, sides)));
         for (index, part) in places.iter().enumerate() {
            assert_eq!(
               read4(&mended, 2 * index * QUAD_BYTES + MASK),
               read4(&together, part * QUAD_BYTES + MASK),
               "part {part}, filled {is_filled}"
            );
         }
         assert_eq!(saved.len(), row.len());
         for (at, sides) in saved.into_iter().rev() {
            write4(&mut mended, at, sides);
         }
         assert!(mended == before);
      }
   }

   #[test]
   fn quads_of_one_card_differ_only_in_mask_and_corners() {
      let one: Quad = [7; QUAD_BYTES];
      let with = |at: usize| {
         let mut other = one;
         other[at] = 8;
         same_look(&one, &other)
      };
      for at in [MASK, KIND - 1, MARKS, BORDER - 1, RADII, QUAD_BYTES - 1] {
         assert!(with(at), "{at}");
      }
      for at in [0, MASK - 1, KIND, MARKS - 1, BORDER, RADII - 1] {
         assert!(!with(at), "{at}");
      }
   }
}
