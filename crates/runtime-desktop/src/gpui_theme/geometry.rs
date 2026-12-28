pub(super) const QUAD_SIZE: usize = 160;

const BOUNDS: usize = 8;
const MASK: usize = 24;
const KIND: usize = 40;
const RADII: usize = 128;
const WIDTHS: usize = 144;
const NUMBER: usize = 4;

type Quad = [u8; QUAD_SIZE];

pub(super) fn read4(bytes: &[u8], at: usize) -> [f32; 4] {
   let (numbers, _) = bytes[at..at + 4 * NUMBER].as_chunks::<NUMBER>();
   std::array::from_fn(|side| f32::from_le_bytes(numbers[side]))
}

pub(super) fn write4(bytes: &mut [u8], at: usize, sides: [f32; 4]) {
   let (numbers, _) = bytes[at..at + 4 * NUMBER].as_chunks_mut::<NUMBER>();
   for (number, side) in numbers.iter_mut().zip(sides) {
      *number = side.to_le_bytes();
   }
}

pub(super) fn scaled_radii(bounds: [f32; 4], radii: [f32; 4], scale: f32) -> [f32; 4] {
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

fn same_look(one: &Quad, two: &Quad) -> bool {
   one[..MASK] == two[..MASK] && one[KIND..RADII] == two[KIND..RADII]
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
      let larger = scaled_radii(read4(model, BOUNDS), shape.radii, scale);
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
         let is_split = shown.clone().count() == count
            && shown
               .clone()
               .zip(&masks)
               .enumerate()
               .all(|(index, ((part, area), mask))| {
                  (part == 0) == (with_center && index == 0) && area.is_about(*mask)
               });
         if is_split {
            let moved = shown_parts(&new, clip, filled);
            let numbers = |(part, _)| part;
            if !moved.clone().map(numbers).eq(shown.map(numbers)) {
               return None;
            }
            for (mask, (_, area)) in masks.iter_mut().zip(moved) {
               *mask = area;
            }
            return Some(Self { masks, count });
         }
      }
      None
   }
}

pub(super) fn repair_quad_partitions(
   quads: &mut [u8],
   scale: f32,
   mut save: impl FnMut(usize, [f32; 4]),
) {
   let (quads, _) = quads.as_chunks_mut::<QUAD_SIZE>();
   let mut at = 0;
   while at < quads.len() {
      let Some(split) = Split::of(&quads[at..], scale) else {
         at += 1;
         continue;
      };
      for mask in &split.masks[..split.count] {
         save(at * QUAD_SIZE + MASK, read4(&quads[at], MASK));
         write4(&mut quads[at], MASK, mask.sides());
         at += 1;
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_real_corners_grow_and_never_past_half_a_side() {
      let card = [0.0, 0.0, 100.0, 80.0];
      let radii = [0.5, 0.0, 24.0, 8.0];
      assert_eq!(scaled_radii(card, radii, 2.0), [0.5, 0.0, 24.0, 16.0]);
      assert_eq!(
         scaled_radii([0.0, 0.0, 10.0, 30.0], [8.0; 4], 2.0),
         [5.0; 4]
      );
      for unknown in [[0.0; 4], [0.0, 0.0, f32::NAN, 9.0], [0.0, 0.0, 9.0, -1.0]] {
         assert_eq!(scaled_radii(unknown, [20.0; 4], 2.0), [40.0; 4]);
         assert_eq!(scaled_radii(unknown, [20.0; 4], 4.0), [64.0; 4]);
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

   #[test]
   fn quads_of_one_card_differ_only_in_mask_and_corners() {
      let one: Quad = [7; QUAD_SIZE];
      let with = |at: usize| {
         let mut other = one;
         other[at] = 8;
         same_look(&one, &other)
      };
      for at in [MASK, KIND - 1, RADII, QUAD_SIZE - 1] {
         assert!(with(at), "{at}");
      }
      for at in [0, MASK - 1, KIND, RADII - 1] {
         assert!(!with(at), "{at}");
      }
   }
}
