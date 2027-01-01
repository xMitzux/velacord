use super::{
   geometry::{
      QUAD_BYTES,
      read4,
   },
   pictures::PICTURE_BYTES,
};
use crate::glass::Pane;

pub(super) const LETTER_BYTES: usize = 120;
const QUAD_BOUNDS: usize = 8;
const PICTURE_BOUNDS: usize = 48;
const LETTER_BOUNDS: usize = 40;
const COLOR: usize = 72;
const FEWEST: usize = 3;
const LARGEST_SIDE: f32 = 100_000.0;

const SOFT_START: f32 = 10.0;
const NEAREST: f32 = 8.0;
const FURTHEST: f32 = 150.0;
const MOSTLY: f32 = 0.9;
const BESIDE: f32 = 10.0;
const SAME_LINE: f32 = 0.6;

#[derive(Clone, Copy)]
pub(super) struct Drawn<'a> {
   entries:  &'a [u8],
   size:     usize,
   bounds:   usize,
   in_lists: bool,
}

pub(super) const fn quads(entries: &[u8]) -> Drawn<'_> {
   Drawn {
      entries,
      size: QUAD_BYTES,
      bounds: QUAD_BOUNDS,
      in_lists: false,
   }
}

pub(super) const fn pictures(entries: &[u8]) -> Drawn<'_> {
   Drawn {
      entries,
      size: PICTURE_BYTES,
      bounds: PICTURE_BOUNDS,
      in_lists: true,
   }
}

pub(super) const fn letters(entries: &[u8]) -> Drawn<'_> {
   Drawn {
      entries,
      size: LETTER_BYTES,
      bounds: LETTER_BOUNDS,
      in_lists: true,
   }
}

fn is_letter(entry: &[u8]) -> bool {
   let [bounds, mask, color] =
      [LETTER_BOUNDS, LETTER_BOUNDS + 16, COLOR].map(|at| read4(entry, at));
   let [_, _, wide, tall] = bounds;
   wide > 0.0
      && tall > 0.0
      && [bounds, mask]
         .as_flattened()
         .iter()
         .all(|side| side.abs() <= LARGEST_SIDE)
      && color.iter().all(|part| (0.0..=1.0).contains(part))
}

pub(super) fn are_letters(bytes: &[u8]) -> bool {
   bytes.len() >= FEWEST * LETTER_BYTES && bytes.chunks_exact(LETTER_BYTES).all(is_letter)
}

impl Drawn<'_> {
   fn each(&self) -> impl Iterator<Item = [[f32; 4]; 2]> {
      let bounds = self.bounds;
      self
         .entries
         .chunks_exact(self.size)
         .map(move |entry| [read4(entry, bounds), read4(entry, bounds + 16)])
   }
}

fn is_list(mask: [f32; 4], pane: &Pane, scale: f32) -> bool {
   let [x, y, wide, tall] = pane.place;
   let [left, top, mask_wide, mask_tall] = mask;
   let down = (top - y) / scale;
   let beside = BESIDE * scale;
   (NEAREST..=FURTHEST).contains(&down)
      && left >= x - beside
      && left + mask_wide <= x + wide + beside
      && mask_wide >= wide * MOSTLY
      && top + mask_tall >= y + tall / 2.0
}

fn line(drawn: &[Drawn], pane: &Pane, scale: f32) -> Option<f32> {
   let mut lines: Vec<(f32, usize)> = Vec::new();
   let masks = drawn
      .iter()
      .filter(|drawn| drawn.in_lists)
      .flat_map(Drawn::each)
      .map(|[_, mask]| mask);
   for mask in masks.filter(|mask| is_list(*mask, pane, scale)) {
      match lines
         .iter_mut()
         .find(|(line, _)| (*line - mask[1]).abs() < SAME_LINE)
      {
         Some((_, count)) => *count += 1,
         None => lines.push((mask[1], 1)),
      }
   }
   lines
      .into_iter()
      .max_by_key(|(_, count)| *count)
      .map(|(line, _)| line)
}

fn cut_off(drawn: &[Drawn], pane: &Pane, line: f32) -> f32 {
   let [x, _, wide, _] = pane.place;
   drawn
      .iter()
      .flat_map(Drawn::each)
      .filter(|[bounds, mask]| {
         (mask[1] - line).abs() < SAME_LINE
            && bounds[0] >= x
            && bounds[0] < x + wide
            && bounds[1] + bounds[3] > line
      })
      .map(|[bounds, _]| line - bounds[1])
      .fold(0.0, f32::max)
}

pub(super) fn soften(panes: &mut [Pane], drawn: &[Drawn], scale: f32) {
   for pane in panes.iter_mut().filter(|pane| pane.fade > 0.0) {
      if let Some(line) = line(drawn, pane, scale) {
         let soft = cut_off(drawn, pane, line).min(SOFT_START * scale);
         pane.start = [line, soft];
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::window_theme::geometry::write4;

   const LIST: [f32; 4] = [84.0, 98.0, 267.0, 650.0];

   fn pane() -> Pane {
      Pane {
         place: [84.0, 40.0, 267.0, 720.0],
         fade: 26.0,
         ..Pane::default()
      }
   }

   fn entries(shapes: &[[[f32; 4]; 2]]) -> Vec<u8> {
      let mut bytes = vec![0; shapes.len() * LETTER_BYTES];
      for (entry, [bounds, mask]) in bytes.chunks_exact_mut(LETTER_BYTES).zip(shapes) {
         write4(entry, LETTER_BOUNDS, *bounds);
         write4(entry, LETTER_BOUNDS + 16, *mask);
      }
      bytes
   }

   fn start_of(shapes: &[[[f32; 4]; 2]]) -> [f32; 2] {
      let mut panes = [pane()];
      soften(&mut panes, &[letters(&entries(shapes))], 1.0);
      panes[0].start
   }

   #[test]
   fn a_list_that_was_not_scrolled_stays_sharp() {
      let header = [[129.0, 55.0, 12.0, 20.0], [129.0, 55.0, 44.0, 20.0]];
      assert_eq!(start_of(&[header, [[101.0, 110.0, 16.0, 16.0], LIST]]), [
         98.0, 0.0
      ]);
      assert_eq!(start_of(&[header]), [0.0, 0.0]);
   }

   #[test]
   fn what_is_cut_off_at_the_top_fades_as_far_as_it_is_gone() {
      let next = [[101.0, 130.0, 16.0, 16.0], LIST];
      assert_eq!(start_of(&[[[101.0, 94.0, 16.0, 16.0], LIST], next]), [
         98.0, 4.0
      ]);
      assert_eq!(start_of(&[[[101.0, 84.0, 16.0, 16.0], LIST], next]), [
         98.0, 10.0
      ]);
   }

   #[test]
   fn only_a_list_of_letters_is_taken() {
      let one = [[101.0, 110.0, 16.0, 16.0], LIST];
      let list = entries(&[one; 4]);
      assert!(are_letters(&list));
      assert!(!are_letters(&list[..2 * LETTER_BYTES]));
      assert!(!are_letters(&vec![0; 4 * LETTER_BYTES]));
      let mut broken = list;
      write4(&mut broken, LETTER_BYTES + COLOR, [0.0, 7.0, 0.0, 1.0]);
      assert!(!are_letters(&broken));
   }

   #[test]
   fn a_row_cut_by_hand_counts_and_other_areas_do_not() {
      let row = [[92.0, 80.0, 250.0, 34.0], [104.0, 98.0, 226.0, 14.0]];
      let beside = [[500.0, 60.0, 40.0, 60.0], [380.0, 98.0, 960.0, 650.0]];
      let channel = [[101.0, 130.0, 16.0, 16.0], LIST];
      assert_eq!(start_of(&[row, channel]), [98.0, 10.0]);
      assert_eq!(start_of(&[beside, channel]), [98.0, 0.0]);
   }

   #[test]
   fn the_servers_fade_by_their_icons_and_not_by_the_pane_itself() {
      let mut panes = [Pane {
         place: [8.0, 40.0, 56.0, 720.0],
         ..pane()
      }];
      let mut piece = vec![0; QUAD_BYTES];
      write4(&mut piece, QUAD_BOUNDS, [8.0, 40.0, 56.0, 720.0]);
      write4(&mut piece, QUAD_BOUNDS + 16, [9.0, 61.0, 54.0, 677.0]);
      soften(&mut panes, &[quads(&piece)], 1.0);
      assert_eq!(panes[0].start, [0.0, 0.0]);
      let mut icon = vec![0; PICTURE_BYTES];
      write4(&mut icon, PICTURE_BOUNDS, [16.0, 50.0, 40.0, 40.0]);
      write4(&mut icon, PICTURE_BOUNDS + 16, [0.0, 56.0, 72.0, 704.0]);
      soften(&mut panes, &[quads(&piece), pictures(&icon)], 1.0);
      assert_eq!(panes[0].start, [56.0, 6.0]);
   }
}
