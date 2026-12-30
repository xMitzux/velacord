use phoenix_runtime::{
   Dock,
   Edge,
   Hold,
   ScreenPart,
   ScreenPiece,
   ScreenPlace,
   Spot,
};

use crate::layout::{
   Rect,
   least,
};

pub type Point = [f32; 2];
pub type Rects = [Option<Rect>; 7];

const LANE: f32 = 14.0;
pub const LANES: f32 = 36.0;
const SIDE_LANE: f32 = 24.0;
const SIDE_LANES: f32 = 56.0;
const INNER: f32 = 26.0;
const SNAP: f32 = 8.0;
const MOST_ACROSS: f32 = 0.8;
const MOST_ROUND: f32 = 40.0;
const MOST_HISTORY: usize = 100;

pub const ORDER: [ScreenPart; 7] = [
   ScreenPart::TitleBar,
   ScreenPart::Servers,
   ScreenPart::Channels,
   ScreenPart::Members,
   ScreenPart::Panel,
   ScreenPart::Chat,
   ScreenPart::MessageBox,
];

pub const fn at(part: ScreenPart) -> usize {
   match part {
      ScreenPart::Servers => 0,
      ScreenPart::Channels => 1,
      ScreenPart::Chat => 2,
      ScreenPart::Members => 3,
      ScreenPart::Panel => 4,
      ScreenPart::TitleBar => 5,
      ScreenPart::MessageBox => 6,
   }
}

pub const fn name(part: ScreenPart) -> &'static str {
   match part {
      ScreenPart::Servers => "Servers",
      ScreenPart::Channels => "Channels",
      ScreenPart::Chat => "Chat",
      ScreenPart::Members => "Members",
      ScreenPart::Panel => "Your panel",
      ScreenPart::TitleBar => "Title bar",
      ScreenPart::MessageBox => "Message box",
   }
}

pub const fn upright(edge: Edge) -> bool {
   matches!(edge, Edge::Left | Edge::Right)
}

pub const fn hold_name(edge: Edge, hold: Hold) -> &'static str {
   match (upright(edge), hold) {
      (_, Hold::Fill) => "Whole edge",
      (true, Hold::Start) => "Top",
      (true, Hold::Center) => "Middle",
      (true, Hold::End) => "Bottom",
      (false, Hold::Start) => "Left",
      (false, Hold::Center) => "Center",
      (false, Hold::End) => "Right",
   }
}

pub const fn edge_name(edge: Edge) -> &'static str {
   match edge {
      Edge::Left => "Left",
      Edge::Right => "Right",
      Edge::Top => "Top",
      Edge::Bottom => "Bottom",
   }
}

pub trait Sides {
   fn holds(&self, point: Point) -> bool;
   fn overlaps(&self, other: &Rect) -> bool;
}

impl Sides for Rect {
   fn holds(&self, [x, y]: Point) -> bool {
      x >= self.left && x < self.right() && y >= self.top && y < self.bottom()
   }

   fn overlaps(&self, other: &Rect) -> bool {
      self.left < other.right()
         && other.left < self.right()
         && self.top < other.bottom()
         && other.top < self.bottom()
   }
}

pub const fn rect(left: f32, top: f32, wide: f32, tall: f32) -> Rect {
   Rect {
      left,
      top,
      wide,
      tall,
   }
}

pub const fn usual_edge(part: ScreenPart) -> Option<Edge> {
   match part {
      ScreenPart::Servers | ScreenPart::Channels => Some(Edge::Left),
      ScreenPart::Members => Some(Edge::Right),
      ScreenPart::TitleBar => Some(Edge::Top),
      ScreenPart::MessageBox => Some(Edge::Bottom),
      ScreenPart::Chat | ScreenPart::Panel => None,
   }
}

pub const fn can_dock(part: ScreenPart, edge: Edge) -> bool {
   !matches!(part, ScreenPart::TitleBar) || !upright(edge)
}

pub const fn in_order(part: ScreenPart) -> bool {
   !matches!(part, ScreenPart::Chat | ScreenPart::MessageBox)
}

fn home(part: ScreenPart, rects: &Rects, [wide, tall]: [f32; 2]) -> Rect {
   let window = rect(0.0, 0.0, wide, tall);
   if part == ScreenPart::MessageBox {
      rects[at(ScreenPart::Chat)].unwrap_or(window)
   } else {
      window
   }
}

pub const fn edge_of(piece: &ScreenPiece) -> Option<Edge> {
   match piece.place {
      ScreenPlace::Usual => usual_edge(piece.part),
      ScreenPlace::Docked(dock) => Some(dock.edge),
      ScreenPlace::Free(_) => None,
   }
}

const fn across(part: ScreenPart, edge: Edge) -> f32 {
   let (wide, tall) = match part {
      ScreenPart::Servers => (72.0, 72.0),
      ScreenPart::Channels => (264.0, 220.0),
      ScreenPart::Chat => (560.0, 420.0),
      ScreenPart::Members => (264.0, 180.0),
      ScreenPart::Panel => (320.0, 60.0),
      ScreenPart::TitleBar => (180.0, 32.0),
      ScreenPart::MessageBox => (420.0, 72.0),
   };
   if upright(edge) { wide } else { tall }
}

const fn along(part: ScreenPart) -> f32 {
   match part {
      ScreenPart::Panel => 30.0,
      _ => 60.0,
   }
}

pub fn whole(given: &[ScreenPiece]) -> Vec<ScreenPiece> {
   crate::layout::ordered(given)
}

#[cfg(test)]
const fn usual(part: ScreenPart) -> ScreenPiece {
   ScreenPiece {
      part,
      place: ScreenPlace::Usual,
      hidden: false,
      round: None,
      picture: None,
   }
}

pub fn guess(pieces: &[ScreenPiece], [wide, tall]: [f32; 2]) -> Rects {
   let mut rects = Rects::default();
   let mut rest = rect(0.0, 0.0, wide, tall);
   for piece in pieces
      .iter()
      .filter(|piece| !piece.hidden && in_order(piece.part))
   {
      let found = match (piece.place, usual_edge(piece.part)) {
         (ScreenPlace::Free(spot), _) => of_spot(spot, [wide, tall]),
         (ScreenPlace::Docked(dock), _) => cut(&mut rest, piece.part, dock),
         (ScreenPlace::Usual, Some(edge)) => {
            let dock = Dock {
               edge,
               ..Dock::default()
            };
            cut(&mut rest, piece.part, dock)
         },
         (ScreenPlace::Usual, None) => continue,
      };
      rects[at(piece.part)] = Some(found);
   }
   for part in [ScreenPart::Panel, ScreenPart::Chat, ScreenPart::MessageBox] {
      let Some(piece) = pieces
         .iter()
         .find(|piece| piece.part == part && !piece.hidden)
      else {
         continue;
      };
      let mut around = if part == ScreenPart::MessageBox {
         home(part, &rects, [wide, tall])
      } else {
         rest
      };
      rects[at(part)] = Some(match (piece.place, part) {
         (ScreenPlace::Free(spot), _) => of_spot(spot, [wide, tall]),
         (ScreenPlace::Docked(_), ScreenPart::Panel) => continue,
         (ScreenPlace::Docked(dock), _) => cut(&mut around, part, dock),
         (ScreenPlace::Usual, ScreenPart::Panel) => rect(8.0, tall - 76.0, 320.0, 68.0),
         (ScreenPlace::Usual, ScreenPart::MessageBox) => {
            let dock = Dock {
               edge: Edge::Bottom,
               ..Dock::default()
            };
            cut(&mut around, part, dock)
         },
         (ScreenPlace::Usual, _) => around,
      });
   }
   rects
}

fn cut(rest: &mut Rect, part: ScreenPart, dock: Dock) -> Rect {
   let room = [rest.wide, rest.tall];
   let size = if dock.size > 0.0 {
      dock.size
   } else {
      across(part, dock.edge)
   };
   let size = size.min(room[usize::from(!upright(dock.edge))]);
   let strip = match dock.edge {
      Edge::Left => rect(rest.left, rest.top, size, rest.tall),
      Edge::Right => rect(rest.right() - size, rest.top, size, rest.tall),
      Edge::Top => rect(rest.left, rest.top, rest.wide, size),
      Edge::Bottom => rect(rest.left, rest.bottom() - size, rest.wide, size),
   };
   match dock.edge {
      Edge::Left => rest.left += size,
      Edge::Top => rest.top += size,
      Edge::Right | Edge::Bottom => {},
   }
   if upright(dock.edge) {
      rest.wide -= size;
   } else {
      rest.tall -= size;
   }
   if dock.hold == Hold::Fill {
      return strip;
   }
   let full = if upright(dock.edge) {
      strip.tall
   } else {
      strip.wide
   };
   let length = full
      * if dock.length > 0.0 {
         dock.length
      } else {
         along(part)
      }
      .min(100.0)
      / 100.0;
   let skip = match dock.hold {
      Hold::Fill | Hold::Start => 0.0,
      Hold::Center => (full - length) / 2.0,
      Hold::End => full - length,
   };
   if upright(dock.edge) {
      rect(strip.left, strip.top + skip, strip.wide, length)
   } else {
      rect(strip.left + skip, strip.top, length, strip.tall)
   }
}

pub fn of_spot(spot: Spot, [wide, tall]: [f32; 2]) -> Rect {
   let (wide, tall) = (wide / 100.0, tall / 100.0);
   rect(
      spot.across * wide,
      spot.down * tall,
      spot.wide * wide,
      spot.tall * tall,
   )
}

pub fn to_spot(area: Rect, [wide, tall]: [f32; 2]) -> Spot {
   let (wide, tall) = (wide.max(1.0) / 100.0, tall.max(1.0) / 100.0);
   Spot {
      across: area.left / wide,
      down:   area.top / tall,
      wide:   area.wide / wide,
      tall:   area.tall / tall,
   }
}

pub fn inside(part: ScreenPart, area: Rect, around: Rect) -> Rect {
   let [least_wide, least_tall] = least(part);
   let wide = area.wide.max(least_wide).min(around.wide.max(1.0));
   let tall = area.tall.max(least_tall).min(around.tall.max(1.0));
   rect(
      area
         .left
         .clamp(around.left, (around.right() - wide).max(around.left)),
      area
         .top
         .clamp(around.top, (around.bottom() - tall).max(around.top)),
      wide,
      tall,
   )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
   pub area:  Rect,
   pub edge:  Edge,
   pub hold:  Hold,
   pub after: Option<ScreenPart>,
}

impl Zone {
   pub fn label(&self) -> String {
      self.after.map_or_else(
         || {
            format!(
               "{}, {}",
               edge_name(self.edge),
               hold_name(self.edge, self.hold).to_lowercase()
            )
         },
         |part| format!("Next to {}", name(part).to_lowercase()),
      )
   }
}

pub fn zones(
   moving: ScreenPart,
   pieces: &[ScreenPiece],
   rects: &Rects,
   window: [f32; 2],
) -> Vec<Zone> {
   let mut zones = Vec::with_capacity(20);
   let around = home(moving, rects, window);
   let (wide, tall) = (around.wide, around.tall);
   let edges = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];
   for edge in edges.into_iter().filter(|&edge| can_dock(moving, edge)) {
      let (start, full) = if upright(edge) {
         (LANES, 2.0f32.mul_add(-LANES, tall))
      } else {
         (0.0, wide)
      };
      let strip = |near: f32, thick: f32, from: f32, long: f32| {
         match edge {
            Edge::Left => rect(around.left + near, around.top + from, thick, long),
            Edge::Right => {
               rect(
                  around.right() - near - thick,
                  around.top + from,
                  thick,
                  long,
               )
            },
            Edge::Top => rect(around.left + from, around.top + near, long, thick),
            Edge::Bottom => {
               rect(
                  around.left + from,
                  around.bottom() - near - thick,
                  long,
                  thick,
               )
            },
         }
      };
      let (lane, lanes) = if upright(edge) {
         (SIDE_LANE, SIDE_LANES)
      } else {
         (LANE, LANES)
      };
      zones.push(Zone {
         area: strip(0.0, lane, start, full),
         edge,
         hold: Hold::Fill,
         after: None,
      });
      let third = full / 3.0;
      for (hold, skip) in [
         (Hold::Start, 0.0),
         (Hold::Center, third),
         (Hold::End, 2.0 * third),
      ] {
         zones.push(Zone {
            area: strip(lane, lanes - lane, start + skip, third),
            edge,
            hold,
            after: None,
         });
      }
   }
   if !in_order(moving) {
      return zones;
   }
   let others = pieces
      .iter()
      .filter(|piece| piece.part != moving && !piece.hidden && in_order(piece.part));
   for piece in others {
      let (Some(edge), Some(own)) = (edge_of(piece), rects[at(piece.part)]) else {
         continue;
      };
      if !can_dock(moving, edge) {
         continue;
      }
      let area = match edge {
         Edge::Left => rect(own.right() - 4.0, own.top, INNER, own.tall),
         Edge::Right => rect(own.left - INNER + 4.0, own.top, INNER, own.tall),
         Edge::Top => rect(own.left, own.bottom() - 4.0, own.wide, INNER),
         Edge::Bottom => rect(own.left, own.top - INNER + 4.0, own.wide, INNER),
      };
      zones.push(Zone {
         area,
         edge,
         hold: Hold::Fill,
         after: Some(piece.part),
      });
   }
   zones
}

pub fn zone_at(zones: &[Zone], point: Point, window: [f32; 2]) -> Option<Zone> {
   let nearest = [
      point[0].clamp(0.0, (window[0] - 1.0).max(0.0)),
      point[1].clamp(0.0, (window[1] - 1.0).max(0.0)),
   ];
   zones.iter().find(|zone| zone.area.holds(nearest)).copied()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Line {
   Upright(f32),
   Flat(f32),
}

fn snap(starts: &[f32], lines: &[f32]) -> Option<(f32, f32)> {
   starts
      .iter()
      .flat_map(|own| lines.iter().map(move |line| (line - own, *line)))
      .filter(|(off, _)| off.abs() <= SNAP)
      .min_by(|(a, _), (b, _)| a.abs().total_cmp(&b.abs()))
}

fn marks(skip: ScreenPart, rects: &Rects, window: [f32; 2]) -> [Vec<f32>; 2] {
   let mut across = vec![window[0] / 2.0, 0.0, window[0]];
   let mut down = vec![window[1] / 2.0, 0.0, window[1]];
   for (index, own) in rects.iter().enumerate() {
      if index == at(skip) {
         continue;
      }
      if let Some(own) = own {
         across.extend([own.left, own.right()]);
         down.extend([own.top, own.bottom()]);
      }
   }
   [across, down]
}

pub fn moved(
   part: ScreenPart,
   start: Rect,
   by: Point,
   snaps: bool,
   rects: &Rects,
   window: [f32; 2],
) -> (Rect, Vec<Line>) {
   let around = home(part, rects, window);
   let wanted = rect(
      start.left + by[0],
      start.top + by[1],
      start.wide,
      start.tall,
   );
   let mut area = inside(part, wanted, around);
   let mut lines = Vec::new();
   if snaps {
      let [across, down] = marks(part, rects, window);
      if let Some((off, line)) = snap(
         &[area.left + area.wide / 2.0, area.left, area.right()],
         &across,
      ) {
         area.left += off;
         lines.push(Line::Upright(line));
      }
      if let Some((off, line)) = snap(
         &[area.top + area.tall / 2.0, area.top, area.bottom()],
         &down,
      ) {
         area.top += off;
         lines.push(Line::Flat(line));
      }
      area = inside(part, area, around);
   }
   (area, lines)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grip {
   pub x: i8,
   pub y: i8,
}

pub fn grips(piece: &ScreenPiece) -> Vec<Grip> {
   let (edge, hold) = match (piece.place, usual_edge(piece.part)) {
      (ScreenPlace::Docked(dock), _) => (dock.edge, dock.hold),
      (ScreenPlace::Usual, Some(edge)) => (edge, Hold::Fill),
      _ => {
         return [
            (0, -1),
            (0, 1),
            (-1, 0),
            (1, 0),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
         ]
         .map(|(x, y)| Grip { x, y })
         .to_vec();
      },
   };
   let inner = match edge {
      Edge::Left | Edge::Top => 1,
      Edge::Right | Edge::Bottom => -1,
   };
   let grip = |across: i8, along: i8| {
      if upright(edge) {
         Grip {
            x: across,
            y: along,
         }
      } else {
         Grip {
            x: along,
            y: across,
         }
      }
   };
   let ends: &[i8] = match hold {
      Hold::Fill => &[],
      Hold::Start => &[1],
      Hold::Center => &[-1, 1],
      Hold::End => &[-1],
   };
   std::iter::once(grip(inner, 0))
      .filter(|_| piece.part != ScreenPart::TitleBar)
      .chain(ends.iter().map(|&end| grip(0, end)))
      .chain(
         ends
            .iter()
            .filter(|_| piece.part != ScreenPart::TitleBar)
            .map(|&end| grip(inner, end)),
      )
      .collect()
}

pub struct Pull {
   pub grip:  Grip,
   pub start: Rect,
   pub by:    Point,
   pub snaps: bool,
}

pub fn resized(
   piece: &ScreenPiece,
   pull: &Pull,
   rects: &Rects,
   window: [f32; 2],
) -> (ScreenPlace, Vec<Line>) {
   let Pull {
      grip,
      start,
      mut by,
      snaps,
   } = *pull;
   let mut lines = Vec::new();
   if snaps {
      let [across, down] = marks(piece.part, rects, window);
      let side = if grip.x < 0 {
         start.left
      } else {
         start.right()
      };
      if grip.x != 0
         && let Some((off, line)) = snap(&[side + by[0]], &across)
      {
         by[0] += off;
         lines.push(Line::Upright(line));
      }
      let side = if grip.y < 0 {
         start.top
      } else {
         start.bottom()
      };
      if grip.y != 0
         && let Some((off, line)) = snap(&[side + by[1]], &down)
      {
         by[1] += off;
         lines.push(Line::Flat(line));
      }
   }
   let grow = [f32::from(grip.x) * by[0], f32::from(grip.y) * by[1]];
   let place = match solid(piece, start, window) {
      ScreenPlace::Docked(mut dock) => {
         let (over, long) = if upright(dock.edge) { (0, 1) } else { (1, 0) };
         let sides = [start.wide, start.tall];
         let pulled = [grip.x, grip.y];
         if pulled[over] != 0 {
            dock.size = (sides[over] + grow[over]).max(1.0);
         } else if keeps_usual_size(piece) {
            dock.size = 0.0;
         }
         if pulled[long] != 0 {
            let twice = if dock.hold == Hold::Center { 2.0 } else { 1.0 };
            dock.length += share(&dock, sides[long], window) * twice * grow[long];
         }
         ScreenPlace::Docked(limited(piece.part, dock, window))
      },
      ScreenPlace::Free(_) => {
         let [least_wide, least_tall] = least(piece.part);
         let (left, right) = span(
            [start.left, start.right()],
            grip.x,
            by[0],
            least_wide,
            window[0],
         );
         let (top, bottom) = span(
            [start.top, start.bottom()],
            grip.y,
            by[1],
            least_tall,
            window[1],
         );
         let around = rect(0.0, 0.0, window[0], window[1]);
         let area = inside(
            piece.part,
            rect(left, top, right - left, bottom - top),
            around,
         );
         ScreenPlace::Free(to_spot(area, window))
      },
      ScreenPlace::Usual => ScreenPlace::Usual,
   };
   (place, lines)
}

fn span([start, end]: [f32; 2], side: i8, by: f32, least: f32, room: f32) -> (f32, f32) {
   match side {
      -1 => ((start + by).clamp(0.0, (end - least).max(0.0)), end),
      1 => {
         (
            start,
            (end + by).clamp(start + least, room.max(start + least)),
         )
      },
      _ => (start, end),
   }
}

fn share(dock: &Dock, side: f32, window: [f32; 2]) -> f32 {
   if dock.length > 0.0 && side > 1.0 {
      dock.length / side
   } else {
      100.0 / window[usize::from(upright(dock.edge))].max(1.0)
   }
}

fn limited(part: ScreenPart, dock: Dock, window: [f32; 2]) -> Dock {
   let (across, along) = if upright(dock.edge) {
      (window[0], window[1])
   } else {
      (window[1], window[0])
   };
   let smallest = least(part);
   let (thin, short) = if upright(dock.edge) {
      (smallest[0], smallest[1])
   } else {
      (smallest[1], smallest[0])
   };
   Dock {
      size: if dock.size > 0.0 {
         dock
            .size
            .clamp(thin, (across * MOST_ACROSS).max(thin))
            .round()
      } else {
         0.0
      },
      length: if dock.hold == Hold::Fill {
         0.0
      } else {
         let least = (short / along.max(1.0) * 100.0).min(100.0);
         (dock.length.clamp(least, 100.0) * 100.0).round() / 100.0
      },
      ..dock
   }
}

fn whole_window(part: ScreenPart, area: Rect, window: [f32; 2]) -> Rect {
   inside(part, area, rect(0.0, 0.0, window[0], window[1]))
}

fn keeps_usual_size(piece: &ScreenPiece) -> bool {
   matches!(piece.place, ScreenPlace::Docked(dock) if dock.size <= 0.0)
}

fn solid(piece: &ScreenPiece, area: Rect, window: [f32; 2]) -> ScreenPlace {
   match (piece.place, usual_edge(piece.part)) {
      (ScreenPlace::Usual, Some(edge)) => {
         ScreenPlace::Docked(Dock {
            edge,
            hold: Hold::Fill,
            size: if upright(edge) { area.wide } else { area.tall },
            length: 0.0,
         })
      },
      (ScreenPlace::Usual, None) => {
         ScreenPlace::Free(to_spot(whole_window(piece.part, area, window), window))
      },
      (ScreenPlace::Docked(dock), _) => {
         let sides = if upright(dock.edge) {
            [area.wide, area.tall]
         } else {
            [area.tall, area.wide]
         };
         ScreenPlace::Docked(Dock {
            size: if dock.size > 0.0 { dock.size } else { sides[0] },
            length: if dock.length > 0.0 || dock.hold == Hold::Fill {
               dock.length
            } else {
               (sides[1] / window[usize::from(upright(dock.edge))].max(1.0) * 100.0).min(100.0)
            },
            ..dock
         })
      },
      (place, _) => place,
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
   Wide,
   Tall,
   Left,
   Top,
   Round,
}

#[derive(Clone, Debug)]
pub struct Work {
   pub pieces: Vec<ScreenPiece>,
   past:       Vec<Vec<ScreenPiece>>,
   future:     Vec<Vec<ScreenPiece>>,
   same:       Option<(ScreenPart, Measure)>,
}

impl Work {
   pub fn new(given: &[ScreenPiece]) -> Self {
      Self {
         pieces: whole(given),
         past:   Vec::new(),
         future: Vec::new(),
         same:   None,
      }
   }

   pub const fn can_undo(&self) -> bool {
      !self.past.is_empty()
   }

   pub const fn can_redo(&self) -> bool {
      !self.future.is_empty()
   }

   pub fn undo(&mut self) {
      if let Some(before) = self.past.pop() {
         self
            .future
            .push(std::mem::replace(&mut self.pieces, before));
      }
      self.same = None;
   }

   pub fn redo(&mut self) {
      if let Some(after) = self.future.pop() {
         self.past.push(std::mem::replace(&mut self.pieces, after));
      }
      self.same = None;
   }

   pub fn kept(&mut self, before: Vec<ScreenPiece>, same: Option<(ScreenPart, Measure)>) {
      if before == self.pieces {
         return;
      }
      if same.is_none() || same != self.same {
         self.past.push(before);
         if self.past.len() > MOST_HISTORY {
            self.past.remove(0);
         }
      }
      self.future.clear();
      self.same = same;
   }

   fn change(
      &mut self,
      same: Option<(ScreenPart, Measure)>,
      change: impl FnOnce(&mut Vec<ScreenPiece>),
   ) {
      let before = self.pieces.clone();
      change(&mut self.pieces);
      self.kept(before, same);
   }

   pub fn piece(&self, part: ScreenPart) -> &ScreenPiece {
      &self.pieces[self.index(part)]
   }

   fn index(&self, part: ScreenPart) -> usize {
      self
         .pieces
         .iter()
         .position(|piece| piece.part == part)
         .unwrap_or(0)
   }

   fn place(&mut self, part: ScreenPart, place: ScreenPlace) {
      let index = self.index(part);
      self.change(None, |pieces| pieces[index].place = place);
   }

   pub fn show_place(&mut self, part: ScreenPart, place: ScreenPlace) {
      let index = self.index(part);
      self.pieces[index].place = place;
   }

   pub fn put(&mut self, part: ScreenPart, zone: &Zone, window: [f32; 2]) {
      let pieces = put(&self.pieces, part, zone, window);
      self.change(None, |own| *own = pieces);
   }

   pub fn dock(&mut self, part: ScreenPart, edge: Edge, window: [f32; 2]) {
      if !can_dock(part, edge) {
         return;
      }
      let piece = self.piece(part);
      let hold = match piece.place {
         ScreenPlace::Docked(dock) => dock.hold,
         _ => Hold::Fill,
      };
      let dock = dock_for(piece, edge, hold, window);
      self.place(part, ScreenPlace::Docked(dock));
   }

   pub fn free(&mut self, part: ScreenPart, area: Rect, window: [f32; 2]) {
      self.place(
         part,
         ScreenPlace::Free(to_spot(whole_window(part, area, window), window)),
      );
   }

   pub fn hold(&mut self, part: ScreenPart, hold: Hold, window: [f32; 2]) {
      let piece = self.piece(part);
      if let Some(edge) = edge_of(piece) {
         let dock = dock_for(piece, edge, hold, window);
         self.place(part, ScreenPlace::Docked(dock));
      }
   }

   pub fn align(&mut self, part: ScreenPart, down: bool, share: f32) {
      if let ScreenPlace::Free(mut spot) = self.piece(part).place {
         if down {
            spot.down = (100.0 - spot.tall).max(0.0) * share;
         } else {
            spot.across = (100.0 - spot.wide).max(0.0) * share;
         }
         self.place(part, ScreenPlace::Free(spot));
      }
   }

   pub fn hide(&mut self, part: ScreenPart, hidden: bool) {
      let index = self.index(part);
      self.change(None, |pieces| pieces[index].hidden = hidden);
   }

   pub fn reset(&mut self, part: ScreenPart) {
      let index = self.index(part);
      self.change(None, |pieces| {
         let picture = pieces.remove(index).picture;
         *pieces = whole(pieces);
         if let Some(piece) = pieces.iter_mut().find(|piece| piece.part == part) {
            piece.picture = picture;
         }
      });
   }

   pub fn reset_all(&mut self) {
      self.change(None, |pieces| {
         let old = std::mem::replace(pieces, whole(&[]));
         for piece in pieces {
            piece.picture = old
               .iter()
               .find(|known| known.part == piece.part)
               .and_then(|known| known.picture.clone());
         }
      });
   }

   pub fn neighbour(&self, part: ScreenPart, outward: bool) -> Option<usize> {
      if !in_order(part) {
         return None;
      }
      let index = self.index(part);
      let edge = edge_of(&self.pieces[index])?;
      let found = |same: bool| {
         let fits = |at: &usize| {
            let piece = &self.pieces[*at];
            !piece.hidden
               && in_order(piece.part)
               && edge_of(piece).is_some_and(|known| !same || known == edge)
         };
         if outward {
            (0..index).rev().find(fits)
         } else {
            (index + 1..self.pieces.len()).find(fits)
         }
      };
      found(true).or_else(|| found(false))
   }

   pub fn step(&mut self, part: ScreenPart, outward: bool) {
      if let Some(other) = self.neighbour(part, outward) {
         let index = self.index(part);
         self.change(None, |pieces| {
            let piece = pieces.remove(index);
            pieces.insert(other, piece);
         });
      }
   }

   pub fn can(&self, part: ScreenPart, measure: Measure) -> bool {
      if measure == Measure::Round {
         return true;
      }
      let (edge, hold) = match (self.piece(part).place, usual_edge(part)) {
         (ScreenPlace::Free(_), _) => return true,
         (ScreenPlace::Usual, None) => return matches!(measure, Measure::Wide | Measure::Tall),
         (ScreenPlace::Usual, Some(edge)) => (edge, Hold::Fill),
         (ScreenPlace::Docked(dock), _) => (dock.edge, dock.hold),
      };
      match measure {
         Measure::Tall if part == ScreenPart::TitleBar => false,
         Measure::Wide => upright(edge) || hold != Hold::Fill,
         Measure::Tall => !upright(edge) || hold != Hold::Fill,
         Measure::Left | Measure::Top | Measure::Round => false,
      }
   }

   pub fn nudge(
      &mut self,
      part: ScreenPart,
      measure: Measure,
      by: f32,
      area: Rect,
      window: [f32; 2],
   ) {
      if !self.can(part, measure) {
         return;
      }
      let index = self.index(part);
      let same = Some((part, measure));
      if measure == Measure::Round {
         let next = match self.pieces[index].round {
            None => (by > 0.0).then_some(0.0),
            Some(round) => (round + by >= 0.0).then_some((round + by).min(MOST_ROUND)),
         };
         self.change(same, |pieces| pieces[index].round = next);
         return;
      }
      let place = match solid(&self.pieces[index], area, window) {
         ScreenPlace::Docked(mut dock) => {
            if upright(dock.edge) == (measure == Measure::Wide) {
               dock.size = (dock.size + by).max(1.0);
            } else {
               if keeps_usual_size(&self.pieces[index]) {
                  dock.size = 0.0;
               }
               let side = if upright(dock.edge) {
                  area.tall
               } else {
                  area.wide
               };
               dock.length += share(&dock, side, window) * by;
            }
            ScreenPlace::Docked(limited(part, dock, window))
         },
         ScreenPlace::Free(spot) => {
            let mut own = of_spot(spot, window);
            match measure {
               Measure::Wide => own.wide = (own.wide + by).min(window[0] - own.left),
               Measure::Tall => own.tall = (own.tall + by).min(window[1] - own.top),
               Measure::Left => own.left += by,
               Measure::Top => own.top += by,
               Measure::Round => {},
            }
            ScreenPlace::Free(to_spot(whole_window(part, own, window), window))
         },
         ScreenPlace::Usual => return,
      };
      self.change(same, |pieces| pieces[index].place = place);
   }

   pub fn arrow(
      &mut self,
      part: ScreenPart,
      [x, y]: Point,
      resize: bool,
      area: Rect,
      window: [f32; 2],
   ) {
      let sideways = y == 0.0;
      let by = if sideways { x } else { y };
      let size = if sideways {
         Measure::Wide
      } else {
         Measure::Tall
      };
      if resize {
         self.nudge(part, size, by, area, window);
         return;
      }
      let Some(edge) = edge_of(self.piece(part)) else {
         if self.piece(part).place == ScreenPlace::Usual {
            self.free(part, area, window);
         }
         let place = if sideways {
            Measure::Left
         } else {
            Measure::Top
         };
         self.nudge(part, place, by, area, window);
         return;
      };
      if upright(edge) == sideways {
         let by = if matches!(edge, Edge::Left | Edge::Top) {
            by
         } else {
            -by
         };
         self.nudge(part, size, by, area, window);
      } else if let ScreenPlace::Docked(dock) = self.piece(part).place {
         let hold = match (dock.hold, by > 0.0) {
            (Hold::Fill, _) => return,
            (Hold::Start, true) | (Hold::End, false) => Hold::Center,
            (Hold::Center | Hold::End, true) => Hold::End,
            (Hold::Center | Hold::Start, false) => Hold::Start,
         };
         self.hold(part, hold, window);
      }
   }
}

fn dock_for(piece: &ScreenPiece, edge: Edge, hold: Hold, window: [f32; 2]) -> Dock {
   let (mut size, mut length) = (0.0, 0.0_f32);
   if let ScreenPlace::Docked(dock) = piece.place
      && upright(dock.edge) == upright(edge)
   {
      (size, length) = (dock.size, dock.length);
   }
   if length <= 0.0 {
      length = along(piece.part);
   }
   let dock = Dock {
      edge,
      hold,
      size,
      length,
   };
   limited(piece.part, dock, window)
}

pub fn put(
   pieces: &[ScreenPiece],
   part: ScreenPart,
   zone: &Zone,
   window: [f32; 2],
) -> Vec<ScreenPiece> {
   let mut pieces = pieces.to_vec();
   let Some(index) = pieces.iter().position(|piece| piece.part == part) else {
      return pieces;
   };
   let mut piece = pieces.remove(index);
   piece.place = ScreenPlace::Docked(dock_for(&piece, zone.edge, zone.hold, window));
   let to = zone
      .after
      .and_then(|after| pieces.iter().position(|known| known.part == after))
      .map_or(0, |found| found + 1);
   pieces.insert(to, piece);
   pieces
}

#[cfg(test)]
mod tests {
   use super::*;

   const WINDOW: [f32; 2] = [1341.0, 873.0];

   fn docked(part: ScreenPart, edge: Edge, hold: Hold, size: f32, length: f32) -> ScreenPiece {
      ScreenPiece {
         place: ScreenPlace::Docked(Dock {
            edge,
            hold,
            size,
            length,
         }),
         ..usual(part)
      }
   }

   fn area(work: &Work, part: ScreenPart) -> Rect {
      guess(&work.pieces, WINDOW)[at(part)].expect("shown")
   }

   #[test]
   fn every_area_is_there_once() {
      let given = [
         docked(ScreenPart::Chat, Edge::Left, Hold::Fill, 100.0, 0.0),
         usual(ScreenPart::Chat),
      ];
      let pieces = whole(&given);
      assert_eq!(pieces.len(), 7);
      assert_eq!(
         pieces.iter().find(|piece| piece.part == ScreenPart::Chat),
         Some(&given[0])
      );
      for part in ScreenPart::ALL {
         assert_eq!(pieces.iter().filter(|piece| piece.part == part).count(), 1);
      }
   }

   #[test]
   fn the_usual_areas_do_not_cover_each_other() {
      let rects = guess(&whole(&[]), WINDOW);
      let solid = [
         ScreenPart::TitleBar,
         ScreenPart::Servers,
         ScreenPart::Channels,
         ScreenPart::Members,
         ScreenPart::Chat,
      ]
      .map(|part| rects[at(part)].expect("shown"));
      for (index, one) in solid.iter().enumerate() {
         assert!(solid[index + 1..].iter().all(|other| !one.overlaps(other)));
      }
   }

   #[test]
   fn the_window_edge_wins_over_an_inner_edge() {
      let pieces = whole(&[]);
      let rects = guess(&pieces, WINDOW);
      let zones = zones(ScreenPart::Members, &pieces, &rects, WINDOW);
      let hit = |point: Point| zones.iter().find(|zone| zone.area.holds(point)).copied();
      let found = hit([5.0, 400.0]).expect("left edge");
      assert_eq!(
         (found.edge, found.hold, found.after),
         (Edge::Left, Hold::Fill, None)
      );
      let found = hit([670.0, 860.0]).expect("bottom edge");
      assert_eq!((found.edge, found.hold), (Edge::Bottom, Hold::Fill));
      let found = hit([670.0, 845.0]).expect("bottom middle");
      assert_eq!((found.edge, found.hold), (Edge::Bottom, Hold::Center));
      let found = hit([25.0, 800.0]).expect("left end");
      assert_eq!((found.edge, found.hold), (Edge::Left, Hold::End));
      let found = hit([80.0, 400.0]).expect("beside the server list");
      assert_eq!(
         (found.edge, found.after),
         (Edge::Left, Some(ScreenPart::Servers))
      );
      let found = hit([670.0, 45.0]).expect("under the title bar");
      assert_eq!(found.after, Some(ScreenPart::TitleBar));
      assert_eq!(hit([670.0, 400.0]), None);
   }

   #[test]
   fn a_drop_past_the_edge_still_docks() {
      let rects = [None; 7];
      let window = [1000.0, 800.0];
      let zones = zones(ScreenPart::Channels, &[], &rects, window);
      for (point, edge) in [
         ([1004.0, 400.0], Edge::Right),
         ([-3.0, 400.0], Edge::Left),
         ([982.0, 400.0], Edge::Right),
      ] {
         let zone = zone_at(&zones, point, window).expect("a zone");
         assert_eq!((zone.edge, zone.hold), (edge, Hold::Fill));
      }
      assert!(zone_at(&zones, [500.0, 400.0], window).is_none());
   }

   #[test]
   fn dropping_decides_the_order() {
      let mut work = Work::new(&[]);
      let zone = |edge, after| {
         Zone {
            area: Rect::default(),
            edge,
            hold: Hold::Fill,
            after,
         }
      };
      work.put(
         ScreenPart::Members,
         &zone(Edge::Left, Some(ScreenPart::Servers)),
         WINDOW,
      );
      assert_eq!(area(&work, ScreenPart::Members).left, 72.0);
      assert_eq!(area(&work, ScreenPart::Channels).left, 72.0 + 264.0);
      work.put(ScreenPart::Servers, &zone(Edge::Bottom, None), WINDOW);
      let servers = area(&work, ScreenPart::Servers);
      assert_eq!((servers.wide, servers.bottom()), (1341.0, 873.0));
      work.undo();
      work.undo();
      assert_eq!(work.pieces, whole(&[]));
      work.redo();
      assert_eq!(area(&work, ScreenPart::Members).left, 72.0);
   }

   #[test]
   fn moving_snaps_to_the_middle_and_to_other_areas() {
      let rects = guess(&whole(&[]), WINDOW);
      let start = rect(300.0, 300.0, 240.0, 100.0);
      let (found, lines) = moved(
         ScreenPart::Panel,
         start,
         [255.0, 41.0],
         true,
         &rects,
         WINDOW,
      );
      assert_eq!(found.left + found.wide / 2.0, 670.5);
      assert!(lines.contains(&Line::Upright(670.5)));
      let (found, lines) = moved(
         ScreenPart::Panel,
         start,
         [255.0, 41.0],
         false,
         &rects,
         WINDOW,
      );
      assert_eq!((found.left, found.top), (555.0, 341.0));
      assert!(lines.is_empty());
      let (found, _) = moved(
         ScreenPart::Panel,
         start,
         [9000.0, -9000.0],
         true,
         &rects,
         WINDOW,
      );
      assert_eq!((found.right(), found.top), (1341.0, 0.0));
   }

   #[test]
   fn only_useful_handles_show() {
      let mut piece = usual(ScreenPart::Channels);
      assert_eq!(grips(&piece), [Grip { x: 1, y: 0 }]);
      piece.place = ScreenPlace::Free(Spot::default());
      assert_eq!(grips(&piece).len(), 8);
      let piece = docked(
         ScreenPart::Channels,
         Edge::Bottom,
         Hold::Center,
         100.0,
         300.0,
      );
      let found = grips(&piece);
      assert_eq!(found.len(), 5);
      assert!(found.contains(&Grip { x: 0, y: -1 }) && found.contains(&Grip { x: 1, y: -1 }));
   }

   #[test]
   fn docking_alone_keeps_the_usual_size() {
      let dock = dock_for(
         &usual(ScreenPart::Channels),
         Edge::Right,
         Hold::Fill,
         WINDOW,
      );
      assert_eq!(dock.size, 0.0);
      let piece = docked(ScreenPart::Servers, Edge::Bottom, Hold::Center, 0.0, 50.0);
      let rects = guess(&whole(std::slice::from_ref(&piece)), WINDOW);
      let pull = Pull {
         grip:  Grip { x: 1, y: 0 },
         start: rects[at(ScreenPart::Servers)].expect("shown"),
         by:    [80.0, 0.0],
         snaps: false,
      };
      let (place, _) = resized(&piece, &pull, &rects, WINDOW);
      assert!(matches!(place, ScreenPlace::Docked(dock) if dock.size == 0.0 && dock.length > 50.0));
   }

   #[test]
   fn resizing_stays_within_limits() {
      let rects = guess(&whole(&[]), WINDOW);
      let pull = |start: Rect, x: i8, by: f32| {
         Pull {
            grip: Grip { x, y: 0 },
            start,
            by: [by, 0.0],
            snaps: false,
         }
      };
      let start = rects[at(ScreenPart::Members)].expect("shown");
      let piece = usual(ScreenPart::Members);
      let size = |by: f32| {
         match resized(&piece, &pull(start, -1, by), &rects, WINDOW).0 {
            ScreenPlace::Docked(dock) => dock.size,
            other => panic!("{other:?}"),
         }
      };
      assert_eq!(size(-36.0), 300.0);
      assert_eq!(size(5000.0), 160.0);
      assert_eq!(size(-5000.0), (1341.0 * MOST_ACROSS).round());
      let centered = docked(ScreenPart::Members, Edge::Top, Hold::Center, 150.0, 30.0);
      let pieces = whole(std::slice::from_ref(&centered));
      let start = guess(&pieces, WINDOW)[at(ScreenPart::Members)].expect("shown");
      let (place, _) = resized(&centered, &pull(start, 1, 50.0), &rects, WINDOW);
      assert!(
         matches!(place, ScreenPlace::Docked(dock) if (dock.length - 30.0 * (start.wide + 100.0) / start.wide).abs() < 0.1 && dock.size == 150.0)
      );
   }

   #[test]
   fn a_free_area_never_leaves_the_window() {
      let start = rect(100.0, 100.0, 200.0, 200.0);
      let piece = ScreenPiece {
         place: ScreenPlace::Free(to_spot(start, WINDOW)),
         ..usual(ScreenPart::Servers)
      };
      for grip in grips(&piece) {
         for by in [[-5000.0, -5000.0], [5000.0, 5000.0], [130.0, -20.0]] {
            let pull = Pull {
               grip,
               start,
               by,
               snaps: true,
            };
            let (place, _) = resized(&piece, &pull, &Rects::default(), WINDOW);
            let ScreenPlace::Free(spot) = place else {
               panic!("{place:?}");
            };
            let found = of_spot(spot, WINDOW);
            assert!(found.left >= 0.0 && found.top >= 0.0, "{found:?}");
            assert!(
               found.right() <= 1341.1 && found.bottom() <= 873.1,
               "{found:?}"
            );
            assert!(found.wide >= 47.9 && found.tall >= 47.9, "{found:?}");
         }
      }
   }

   #[test]
   fn many_small_steps_undo_at_once() {
      let mut work = Work::new(&[]);
      for _ in 0..5 {
         let own = area(&work, ScreenPart::Channels);
         work.arrow(ScreenPart::Channels, [10.0, 0.0], false, own, WINDOW);
      }
      assert_eq!(area(&work, ScreenPart::Channels).wide, 314.0);
      let own = area(&work, ScreenPart::Channels);
      work.nudge(ScreenPart::Channels, Measure::Round, 4.0, own, WINDOW);
      assert_eq!(work.piece(ScreenPart::Channels).round, Some(0.0));
      work.undo();
      assert_eq!(area(&work, ScreenPart::Channels).wide, 314.0);
      work.undo();
      assert!(!work.can_undo());
      assert_eq!(work.pieces, whole(&[]));
   }

   #[test]
   fn arrows_follow_the_place() {
      let mut work = Work::new(&[]);
      let own = area(&work, ScreenPart::Members);
      work.arrow(ScreenPart::Members, [1.0, 0.0], false, own, WINDOW);
      assert_eq!(area(&work, ScreenPart::Members).wide, 263.0);
      let own = area(&work, ScreenPart::Panel);
      work.arrow(ScreenPart::Panel, [0.0, -10.0], false, own, WINDOW);
      assert!((area(&work, ScreenPart::Panel).top - (own.top - 10.0)).abs() < 0.01);
      work.dock(ScreenPart::Panel, Edge::Bottom, WINDOW);
      work.hold(ScreenPart::Panel, Hold::Start, WINDOW);
      let own = area(&work, ScreenPart::Panel);
      work.arrow(ScreenPart::Panel, [1.0, 0.0], false, own, WINDOW);
      let place = work.piece(ScreenPart::Panel).place;
      assert!(matches!(place, ScreenPlace::Docked(dock) if dock.hold == Hold::Center));
   }

   #[test]
   fn order_buttons_swap_neighbours() {
      let mut work = Work::new(&[]);
      work.step(ScreenPart::Channels, true);
      assert_eq!(area(&work, ScreenPart::Channels).left, 0.0);
      assert_eq!(area(&work, ScreenPart::Servers).left, 264.0);
      work.step(ScreenPart::Channels, false);
      assert_eq!(area(&work, ScreenPart::Servers).left, 0.0);
      assert!(work.neighbour(ScreenPart::Chat, true).is_none());
   }

   #[test]
   fn resetting_keeps_the_picture() {
      let picture = phoenix_runtime::Picture {
         file:     "background-00000000.jpg".into(),
         strength: 1.0,
         blur:     0.0,
         zoom:     1.0,
         across:   0.5,
         down:     0.5,
      };
      let mut work = Work::new(&[ScreenPiece {
         hidden: true,
         picture: Some(picture.clone()),
         ..docked(ScreenPart::Chat, Edge::Left, Hold::Fill, 100.0, 0.0)
      }]);
      work.reset_all();
      let chat = work.piece(ScreenPart::Chat);
      assert_eq!((chat.place, chat.hidden), (ScreenPlace::Usual, false));
      assert_eq!(chat.picture, Some(picture));
      work.undo();
      work.reset(ScreenPart::Chat);
      assert!(work.piece(ScreenPart::Chat).picture.is_some());
   }

   #[test]
   fn the_message_box_stays_in_the_chat() {
      let pieces = whole(&[]);
      let rects = guess(&pieces, WINDOW);
      let chat = rects[at(ScreenPart::Chat)].expect("shown");
      let zones = zones(ScreenPart::MessageBox, &pieces, &rects, WINDOW);
      assert_eq!(zones.len(), 16);
      for zone in zones {
         assert!(zone.after.is_none());
         assert!(zone.area.left >= chat.left && zone.area.right() <= chat.right() + 0.1);
         assert!(zone.area.top >= chat.top && zone.area.bottom() <= chat.bottom() + 0.1);
      }
      let own = rects[at(ScreenPart::MessageBox)].expect("shown");
      let (found, _) = moved(
         ScreenPart::MessageBox,
         own,
         [-900.0, -900.0],
         true,
         &rects,
         WINDOW,
      );
      assert_eq!((found.left, found.top), (chat.left, chat.top));
   }

   #[test]
   fn the_title_bar_only_goes_to_the_top_or_bottom() {
      let pieces = whole(&[]);
      let rects = guess(&pieces, WINDOW);
      let zones = zones(ScreenPart::TitleBar, &pieces, &rects, WINDOW);
      assert!(zones.iter().all(|zone| !upright(zone.edge)));
      let mut work = Work::new(&[]);
      work.dock(ScreenPart::TitleBar, Edge::Left, WINDOW);
      assert!(!work.can_undo());
      assert!(!work.can(ScreenPart::TitleBar, Measure::Tall));
      assert!(grips(work.piece(ScreenPart::TitleBar)).is_empty());
   }

   #[test]
   fn history_has_an_end() {
      let mut work = Work::new(&[]);
      for step in 0..300 {
         work.hide(ScreenPart::Members, step % 2 == 0);
      }
      assert_eq!(work.past.len(), MOST_HISTORY);
   }
}
