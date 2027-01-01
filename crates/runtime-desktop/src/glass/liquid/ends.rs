use std::{
   ffi::c_void,
   ptr::null,
};

use windows_sys::core::HRESULT;

use super::{
   super::{
      Above,
      Pane,
   },
   com::{
      Com,
      ask,
   },
   painter::{
      failed,
      make_room,
      make_shader,
      sides,
   },
};

const STRIP: &[u8] = include_bytes!("../liquid.strip.bin");
const FADE: &[u8] = include_bytes!("../liquid.fade.bin");

const MAKE_VERTEX_SHADER: usize = 12;
const MAKE_PIXEL_SHADER: usize = 15;
const MAKE_BLEND: usize = 20;

const SPOTS: usize = 64;
const COVERS: usize = 12;
const DIM: usize = 1 + 3 * SPOTS + COVERS;
const ROWS: usize = DIM + 1;
const BESIDE: f32 = 2.0;
const RIM: f32 = 2.0;
const GONE: f32 = 0.3;
const PAST_END: f32 = 0.35;

const BY_COLOR: u32 = 16;
const BY_THE_REST: u32 = 17;
const BY_STRENGTH: u32 = 18;
const BY_WHAT_IS_LEFT: u32 = 19;
const ADD: u32 = 1;
const ALL_COLORS: u8 = 15;

pub type Room = [[f32; 4]; ROWS];
pub type Cut = ([i32; 4], [i32; 2]);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Blend {
   is_on:       i32,
   color:       [u32; 3],
   strength:    [u32; 3],
   write_masks: u8,
}

#[repr(C)]
#[derive(Default)]
struct BlendKind {
   by_coverage: i32,
   is_apart:    i32,
   targets:     [Blend; 8],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
   place: [f32; 4],
   shift: [f32; 2],
   fades: [f32; 2],
   frame: [f32; 4],
}

#[derive(Clone, Copy)]
struct Edge {
   sides: [f32; 2],
   rows:  [f32; 2],
   fades: [f32; 2],
   frame: [f32; 4],
}

pub struct Ends {
   pub strip: Com,
   pub fade:  Com,
   pub blend: Com,
   pub room:  Com,
}

#[expect(
   clippy::cast_precision_loss,
   reason = "places in a window are small numbers"
)]
fn plain<const N: usize>(places: [i32; N]) -> [f32; N] {
   places.map(|place| place as f32)
}

pub fn spots(panes: &[Pane], cuts: &[Cut], scale: f32) -> Vec<Spot> {
   let ends = panes.iter().flat_map(edges).flatten();
   let rims = panes
      .iter()
      .filter(|pane| pane.fade > 0.0 || pane.is_framed)
      .flat_map(|pane| rims(pane, RIM * scale));
   let mut spots: Vec<_> = ends
      .chain(rims)
      .flat_map(|edge| cuts.iter().filter_map(move |cut| spot(edge, *cut)))
      .collect();
   spots.truncate(SPOTS);
   spots
}

fn edges(pane: &Pane) -> [Option<Edge>; 2] {
   let [x, y, wide, tall] = pane.place;
   let bottom = (y + tall).ceil();
   let [line, soft] = pane.start;
   let sides = [x - BESIDE, 2.0_f32.mul_add(BESIDE, wide)];
   [
      (pane.fade > 0.0).then(|| {
         Edge {
            sides,
            rows: [bottom - pane.fade, pane.fade.mul_add(PAST_END, bottom)],
            fades: [bottom - pane.fade, pane.fade.mul_add(-GONE, bottom)],
            frame: [0.0; 4],
         }
      }),
      (soft > 0.0).then_some(Edge {
         sides,
         rows: [line, line + soft],
         fades: [line + soft, line],
         frame: [0.0; 4],
      }),
   ]
}

fn rims(pane: &Pane, rim: f32) -> impl Iterator<Item = Edge> {
   let [x, y, wide, tall] = pane.place;
   let corner = y + pane.round.max(rim);
   let bottom = y + tall;
   let end = if pane.fade > 0.0 {
      bottom
   } else {
      bottom - pane.round.max(rim)
   };
   let edge = |sides, rows| {
      Edge {
         sides,
         rows,
         fades: [pane.round, 0.0],
         frame: pane.place,
      }
   };
   [
      edge([x, wide], [y, corner]),
      edge([x, rim], [corner, end]),
      edge([x + wide - rim, rim], [corner, end]),
      edge([x, wide], [end, bottom]),
   ]
   .into_iter()
   .filter(|edge| edge.rows[1] > edge.rows[0])
}

fn spot(edge: Edge, (rect, from): Cut) -> Option<Spot> {
   let ([x, wide], [start, end]) = (edge.sides, edge.rows);
   let [left, top, right, below] = plain(rect);
   let [from_x, from_y] = plain(from);
   let shift = [from_x - left, from_y - top];
   let near = [
      (x - shift[0]).max(left).floor(),
      (start - shift[1]).max(top).floor(),
   ];
   let far = [
      (x + wide - shift[0]).min(right).ceil(),
      (end - shift[1]).min(below).ceil(),
   ];
   (far[0] > near[0] && far[1] > near[1]).then(|| {
      Spot {
         place: [near[0], near[1], far[0] - near[0], far[1] - near[1]],
         shift,
         fades: edge.fades,
         frame: edge.frame,
      }
   })
}

pub fn room(spots: &[Spot], above: &Above, sheet: [u32; 2], scale: f32) -> Box<Room> {
   let covers = &above.covers[above.covers.len().saturating_sub(COVERS)..];
   let mut room = Box::new([[0.0; 4]; ROWS]);
   let [wide, tall] = sides(sheet);
   let [count, _] = sides([u32::try_from(covers.len()).unwrap_or(0), 0]);
   room[0] = [wide, tall, count, scale];
   for (at, spot) in spots.iter().take(SPOTS).enumerate() {
      let ([x, y], [from, to]) = (spot.shift, spot.fades);
      room[1 + at] = spot.place;
      room[1 + SPOTS + at] = [x, y, from, to];
      room[1 + 2 * SPOTS + at] = spot.frame;
   }
   room[1 + 3 * SPOTS..][..covers.len()].copy_from_slice(covers);
   room[DIM] = above.dim;
   room
}

impl Ends {
   pub fn new(device: &Com) -> Result<Self, String> {
      let mut kind = BlendKind::default();
      kind.targets[0] = Blend {
         is_on:       1,
         color:       [BY_COLOR, BY_THE_REST, ADD],
         strength:    [BY_STRENGTH, BY_WHAT_IS_LEFT, ADD],
         write_masks: ALL_COLORS,
      };
      let blend = Com::made(|out| unsafe {
         ask!(device, MAKE_BLEND, &raw const kind => *const BlendKind,
              out => *mut *mut c_void; HRESULT)
      })
      .map_err(failed("a blend"))?;
      Ok(Self {
         strip: make_shader(device, MAKE_VERTEX_SHADER, STRIP)?,
         fade: make_shader(device, MAKE_PIXEL_SHADER, FADE)?,
         blend,
         room: make_room(device, size_of::<Room>())?,
      })
   }

   pub fn fill(&self, context: &Com, room: &Room) {
      const UPDATE: usize = 48;
      unsafe {
         ask!(context, UPDATE, self.room.raw() => *mut c_void, 0 => u32, null() => *const c_void,
              room.as_ptr().cast() => *const c_void, 0 => u32, 0 => u32; ());
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn list(place: [f32; 4]) -> Pane {
      Pane {
         place,
         fade: 20.0,
         ..Pane::default()
      }
   }

   fn ends(panes: &[Pane], cuts: &[Cut]) -> Vec<Spot> {
      let mut spots = spots(panes, cuts, 1.0);
      spots.retain(|spot| spot.frame == [0.0; 4]);
      spots
   }

   #[test]
   fn only_the_end_of_a_list_fades() {
      let pane = list([100.0, 40.0, 200.0, 360.0]);
      let whole = ([0, 0, 640, 480], [0, 0]);
      assert_eq!(ends(&[pane], &[whole]), [Spot {
         place: [98.0, 380.0, 204.0, 27.0],
         shift: [0.0, 0.0],
         fades: [380.0, 394.0],
         frame: [0.0; 4],
      }]);
      assert!(spots(&[Pane { fade: 0.0, ..pane }], &[whole], 1.0).is_empty());
      assert!(ends(&[pane], &[([0, 0, 640, 380], [0, 0])]).is_empty());
      assert!(spots(&[pane], &[([0, 0, 90, 480], [0, 0])], 1.0).is_empty());
   }

   #[test]
   fn a_scrolled_list_fades_at_its_top_too() {
      let pane = Pane {
         start: [98.0, 10.0],
         ..list([100.0, 40.0, 200.0, 360.0])
      };
      let whole = ([0, 0, 640, 480], [0, 0]);
      let [end, start] = ends(&[pane], &[whole])[..] else {
         panic!("both ends fade");
      };
      assert_eq!(end.fades, [380.0, 394.0]);
      assert_eq!(start, Spot {
         place: [98.0, 98.0, 204.0, 10.0],
         shift: [0.0, 0.0],
         fades: [108.0, 98.0],
         frame: [0.0; 4],
      });
   }

   #[test]
   fn nothing_sticks_out_of_the_round_corners_of_a_list() {
      let place = [100.0, 40.0, 200.0, 360.0];
      let pane = Pane {
         round: 30.0,
         ..list(place)
      };
      let whole = ([0, 0, 640, 480], [0, 0]);
      let mut rims = spots(&[pane], &[whole], 1.0);
      rims.retain(|spot| spot.frame == place);
      assert!(rims.iter().all(|rim| rim.fades == [30.0, 0.0]));
      let places: Vec<_> = rims.iter().map(|rim| rim.place).collect();
      assert_eq!(places, [
         [100.0, 40.0, 200.0, 30.0],
         [100.0, 70.0, 2.0, 330.0],
         [298.0, 70.0, 2.0, 330.0],
      ]);
   }

   #[test]
   fn a_call_is_framed_all_around_and_nothing_fades() {
      let place = [100.0, 40.0, 200.0, 360.0];
      let pane = Pane {
         round: 30.0,
         fade: 0.0,
         is_framed: true,
         ..list(place)
      };
      let whole = ([0, 0, 640, 480], [0, 0]);
      assert!(ends(&[pane], &[whole]).is_empty());
      let places: Vec<_> = spots(&[pane], &[whole], 1.0)
         .iter()
         .map(|rim| rim.place)
         .collect();
      assert_eq!(places, [
         [100.0, 40.0, 200.0, 30.0],
         [100.0, 70.0, 2.0, 300.0],
         [298.0, 70.0, 2.0, 300.0],
         [100.0, 370.0, 200.0, 30.0],
      ]);
   }

   #[test]
   fn a_piece_of_a_shared_sheet_knows_its_place_in_the_window() {
      let pane = list([100.0, 40.0, 200.0, 360.0]);
      let piece = ([600, 10, 650, 40], [150, 375]);
      assert_eq!(ends(&[pane], &[piece]), [Spot {
         place: [600.0, 15.0, 50.0, 25.0],
         shift: [-450.0, 365.0],
         fades: [380.0, 394.0],
         frame: [0.0; 4],
      }]);
   }

   #[test]
   fn the_last_covers_fit_and_nothing_runs_over() {
      let above = Above {
         covers: (0..20_u8)
            .map(|at| [f32::from(at), 0.0, 1.0, 1.0])
            .collect(),
         dim:    [0.1, 0.2, 0.3, 0.4],
      };
      let many = vec![list([0.0, 0.0, 10.0, 100.0]); SPOTS + 8];
      let spots = spots(&many, &[([0, 0, 10, 100], [0, 0])], 1.0);
      assert_eq!(spots.len(), SPOTS);
      let room = room(&spots, &above, [10, 100], 1.0);
      assert_eq!(room[0], [10.0, 100.0, 12.0, 1.0]);
      assert_eq!(room[1 + 3 * SPOTS], [8.0, 0.0, 1.0, 1.0]);
      assert_eq!(room[DIM - 1], [19.0, 0.0, 1.0, 1.0]);
      assert_eq!(room[DIM], above.dim);
   }
}
