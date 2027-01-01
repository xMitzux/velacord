use super::geometry::{
   read4,
   write4,
};
use crate::glass::Pane;

pub(super) const PICTURE_BYTES: usize = 96;
const CUTTING: usize = 24;
const GRAY: usize = 40;
const STRENGTH: usize = 44;
const BOUNDS: usize = 48;
const MASK: usize = 64;
const RADII: usize = 80;

const FEWEST: usize = 3;
const LARGEST_SHEET: u32 = 1 << 14;
const LARGEST_SIDE: f32 = 100_000.0;
const MOSTLY: f32 = 0.8;
const AT_TOP: f32 = 4.0;
const LEAST_TALL: f32 = 24.0;
const HEADER: f32 = 52.0;

fn is_picture(entry: &[u8]) -> bool {
   let [_, _, wide, tall] = read4(entry, CUTTING).map(f32::to_bits);
   let [strength, ..] = read4(entry, STRENGTH);
   let [_, _, bounds_wide, bounds_tall] = read4(entry, BOUNDS);
   let numbers = [BOUNDS, MASK, RADII].map(|at| read4(entry, at));
   let gray = &entry[GRAY..GRAY + 4];
   (1..=LARGEST_SHEET).contains(&wide)
      && (1..=LARGEST_SHEET).contains(&tall)
      && gray[0] <= 1
      && gray[1..] == [0; 3]
      && (0.0..=1.0).contains(&strength)
      && bounds_wide > 0.0
      && bounds_tall > 0.0
      && numbers
         .as_flattened()
         .iter()
         .all(|side| side.abs() <= LARGEST_SIDE)
      && read4(entry, RADII).iter().all(|radius| *radius >= 0.0)
}

pub(super) fn are_pictures(bytes: &[u8]) -> bool {
   bytes.len() >= FEWEST * PICTURE_BYTES && bytes.chunks_exact(PICTURE_BYTES).all(is_picture)
}

fn meet([x, y, wide, tall]: [f32; 4], [left, top, w, h]: [f32; 4]) -> [f32; 4] {
   let from = [x.max(left), y.max(top)];
   let to = [(x + wide).min(left + w), (y + tall).min(top + h)];
   [
      from[0],
      from[1],
      (to[0] - from[0]).max(0.0),
      (to[1] - from[1]).max(0.0),
   ]
}

fn lies_on_top(seen: [f32; 4], pane: &Pane, scale: f32) -> bool {
   let [x, y, wide, tall] = pane.place;
   (seen[1] - y).abs() <= AT_TOP * scale
      && seen[0] >= x - 1.0
      && seen[0] < x + wide
      && seen[2] >= wide * MOSTLY
      && seen[3] >= LEAST_TALL * scale
      && seen[1] + seen[3] < y + tall
}

fn cut(cutting: [u32; 4], bounds: [f32; 4], area: [f32; 4]) -> [u32; 4] {
   #[expect(clippy::cast_precision_loss, reason = "a sheet of pictures is small")]
   let [left, top, wide, tall] = cutting.map(|side| side as f32);
   let share = (area[2] / bounds[2]).max(area[3] / bounds[3]).max(1.0);
   let [grown_wide, grown_tall] = [bounds[2] * share, bounds[3] * share];
   let x = (grown_wide - area[2]) / 2.0;
   let y = (area[1] - bounds[1]).clamp(0.0, grown_tall - area[3]);
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "a part of a picture lies within it"
   )]
   [
      wide.mul_add(x / grown_wide, left),
      tall.mul_add(y / grown_tall, top),
      (wide * area[2] / grown_wide).max(1.0),
      (tall * area[3] / grown_tall).max(1.0),
   ]
   .map(|side| side.round() as u32)
}

pub(super) fn fit(
   pictures: &mut [u8],
   panes: &[Pane],
   scale: f32,
   save: &mut impl FnMut(usize, [f32; 4]),
) {
   for (index, entry) in pictures.chunks_exact_mut(PICTURE_BYTES).enumerate() {
      let (bounds, mask) = (read4(entry, BOUNDS), read4(entry, MASK));
      let seen = meet(bounds, mask);
      let Some(pane) = panes
         .iter()
         .find(|pane| lies_on_top(seen, pane, scale))
         .filter(|_| is_picture(entry))
      else {
         continue;
      };
      let rim = scale.max(1.0).round();
      let [x, y, wide, _] = pane.place;
      let start = index * PICTURE_BYTES;
      if bounds[3] <= HEADER * scale {
         save(start + MASK, mask);
         write4(entry, MASK, [x, y, 0.0, 0.0]);
         continue;
      }
      let area = [
         x + rim,
         y + rim,
         rim.mul_add(-2.0, wide),
         seen[1] + seen[3] - y - rim,
      ];
      let round = (pane.round - rim).clamp(0.0, area[3] / 2.0);
      let cutting = cut(read4(entry, CUTTING).map(f32::to_bits), bounds, area);
      for (at, value) in [
         (CUTTING, cutting.map(f32::from_bits)),
         (BOUNDS, area),
         (MASK, area),
         (RADII, [round, round, 0.0, 0.0]),
      ] {
         save(start + at, read4(entry, at));
         write4(entry, at, value);
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const PANE: Pane = Pane {
      place:     [153.0, 40.0, 286.0, 777.0],
      round:     35.0,
      tint:      [0.0; 4],
      blur:      0.0,
      lens:      1.0,
      shadow:    0.0,
      fade:      0.0,
      start:     [0.0; 2],
      is_framed: false,
   };

   fn picture(cutting: [u32; 4], bounds: [f32; 4], mask: [f32; 4]) -> Vec<u8> {
      let mut entry = vec![0; PICTURE_BYTES];
      write4(&mut entry, CUTTING, cutting.map(f32::from_bits));
      write4(&mut entry, STRENGTH - 12, [0.0, 0.0, 0.0, 1.0]);
      entry[CUTTING..CUTTING + 16].copy_from_slice(cutting.map(u32::to_le_bytes).as_flattened());
      write4(&mut entry, BOUNDS, bounds);
      write4(&mut entry, MASK, mask);
      entry
   }

   #[test]
   fn a_banner_gets_the_corners_of_its_pane_and_everything_comes_back() {
      let mut list = picture([0, 685, 320, 138], [157.0, 41.0, 302.0, 130.0], [
         157.0, 41.0, 278.0, 130.0,
      ]);
      let before = list.clone();
      let mut kept = Vec::new();
      fit(&mut list, &[PANE], 1.0, &mut |at, value| {
         kept.push((at, value))
      });
      assert_eq!(read4(&list, BOUNDS), [154.0, 41.0, 284.0, 130.0]);
      assert_eq!(read4(&list, MASK), [154.0, 41.0, 284.0, 130.0]);
      assert_eq!(read4(&list, RADII), [34.0, 34.0, 0.0, 0.0]);
      assert_eq!(read4(&list, CUTTING).map(f32::to_bits), [10, 685, 301, 138]);
      for (at, value) in kept.into_iter().rev() {
         write4(&mut list, at, value);
      }
      assert_eq!(list, before);
   }

   #[test]
   fn the_blurred_copy_behind_the_header_goes_and_the_banner_stays() {
      let sheet = [0.0, 32.0, 440.0, 899.0];
      let banner = picture([689, 395, 320, 143], [154.0, 1.0, 310.0, 130.0], [
         154.0, 41.0, 284.0, 90.0,
      ]);
      let copy = picture([450, 2, 319, 54], [155.0, 41.0, 309.0, 50.0], sheet);
      let shade = picture([295, 451, 267, 83], [154.0, 41.0, 286.0, 83.0], sheet);
      let mut list = [banner, copy, shade].concat();
      let before = list.clone();
      let mut kept = Vec::new();
      fit(&mut list, &[PANE], 1.0, &mut |at, value| {
         kept.push((at, value))
      });
      let tall = |index: usize| read4(&list[index * PICTURE_BYTES..], MASK)[3];
      assert_eq!([tall(0), tall(1), tall(2)], [90.0, 0.0, 83.0]);
      for (at, value) in kept.into_iter().rev() {
         write4(&mut list, at, value);
      }
      assert_eq!(list, before);
   }

   #[test]
   fn small_pictures_and_pictures_further_down_stay() {
      let mut list = [
         picture([0, 0, 40, 40], [157.0, 41.0, 40.0, 40.0], [
            157.0, 41.0, 278.0, 130.0,
         ]),
         picture([0, 0, 320, 138], [157.0, 300.0, 302.0, 130.0], [
            153.0, 40.0, 286.0, 777.0,
         ]),
         picture([0, 0, 320, 138], [600.0, 41.0, 302.0, 130.0], [
            600.0, 41.0, 302.0, 130.0,
         ]),
      ]
      .concat();
      let before = list.clone();
      fit(&mut list, &[PANE], 1.0, &mut |_, _| {
         panic!("nothing to fit")
      });
      assert_eq!(list, before);
   }

   #[test]
   fn only_a_list_of_pictures_is_taken() {
      let one = picture([0, 0, 40, 40], [16.0, 56.0, 40.0, 40.0], [
         0.0, 56.0, 72.0, 704.0,
      ]);
      let list = [one.clone(), one.clone(), one.clone()].concat();
      assert!(are_pictures(&list));
      assert!(!are_pictures(&one));
      assert!(!are_pictures(&list[8..list.len() - 88]));
      assert!(!are_pictures(&vec![0; 4 * PICTURE_BYTES]));
      let mut broken = list;
      write4(&mut broken, PICTURE_BYTES + BOUNDS, [f32::NAN; 4]);
      assert!(!are_pictures(&broken));
   }
}
