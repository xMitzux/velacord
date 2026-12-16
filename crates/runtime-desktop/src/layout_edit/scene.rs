use phoenix_runtime::{
   Edge,
   Hold,
   ScreenPart,
   ScreenPlace,
};

use super::rules::{
   self,
   Grip,
   Line,
   Measure,
   Point,
   Rects,
   Sides as _,
   Work,
   Zone,
   at,
   edge_name,
   edge_of,
   hold_name,
   rect,
   upright,
};
use crate::layout::Rect;

pub const TOOLS_WIDE: f32 = 600.0;
const CARD_WIDE: f32 = 372.0;
const PAD: f32 = 12.0;
const ROW: f32 = 28.0;
const GAP: f32 = 6.0;
const HINT: f32 = 18.0;
const HANDLE: f32 = 12.0;
const REACH: f32 = 9.0;
const LABEL: f32 = 76.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
   Undo,
   Redo,
   Snap,
   ResetAll,
   Cancel,
   Done,
   Pick(ScreenPart),
   Show(ScreenPart),
   Hide(ScreenPart),
   Reset(ScreenPart),
   Dock(ScreenPart, Edge),
   Free(ScreenPart),
   Hold(ScreenPart, Hold),
   Align(ScreenPart, bool, u8),
   Less(ScreenPart, Measure),
   More(ScreenPart, Measure),
   Outer(ScreenPart),
   Inner(ScreenPart),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
   Nothing,
   Move(ScreenPart),
   Resize(ScreenPart, Grip),
   MoveTools,
   MoveCard,
   Press(Press),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
   None,
   Shade,
   Card,
   Button,
   Hover,
   Accent,
   AccentSoft,
   AccentFaint,
   Border,
   OnAccent,
   Text,
   Muted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
   Left,
   Center,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
   Arrow,
   Grab,
   Point,
   Across,
   Down,
   Falling,
   Rising,
}

#[derive(Clone, Debug)]
pub struct Shape {
   pub area:   Rect,
   pub fill:   Tone,
   pub border: Option<(Tone, f32)>,
   pub round:  f32,
   pub text:   Option<(String, Tone, f32, f32, Align)>,
   pub cursor: Cursor,
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
   pub shapes: Vec<Shape>,
   pub hits:   Vec<(Rect, Act)>,
}

#[derive(Clone, Debug)]
pub struct Drop {
   pub part:  ScreenPart,
   pub ghost: Rect,
   pub zone:  Option<Zone>,
   pub zones: Vec<Zone>,
}

pub struct View<'a> {
   pub work:    &'a Work,
   pub rects:   &'a Rects,
   pub window:  [f32; 2],
   pub chosen:  Option<ScreenPart>,
   pub hover:   Option<Act>,
   pub snaps:   bool,
   pub tools:   Point,
   pub card:    Point,
   pub drop:    Option<&'a Drop>,
   pub lines:   &'a [Line],
   pub pulling: bool,
}

impl Scene {
   fn shape(&mut self, area: Rect, fill: Tone, border: Option<(Tone, f32)>, round: f32) {
      self.shapes.push(Shape {
         area,
         fill,
         border,
         round,
         text: None,
         cursor: Cursor::Arrow,
      });
   }

   fn text(&mut self, area: Rect, text: &str, tone: Tone, size: f32, weight: f32, align: Align) {
      self.shapes.push(Shape {
         area,
         fill: Tone::None,
         border: None,
         round: 0.0,
         text: Some((text.to_owned(), tone, size, weight, align)),
         cursor: Cursor::Arrow,
      });
   }

   fn hit(&mut self, area: Rect, act: Act, cursor: Cursor) {
      self.hits.push((area, act));
      self.shapes.push(Shape {
         area,
         fill: Tone::None,
         border: None,
         round: 0.0,
         text: None,
         cursor,
      });
   }

   fn button(&mut self, view: &View<'_>, area: Rect, label: &str, press: Press, state: State) {
      let act = Act::Press(press);
      let hovered = view.hover == Some(act);
      let (fill, tone) = match state {
         State::Off => (Tone::None, Tone::Muted),
         State::On | State::Main => (Tone::Accent, Tone::OnAccent),
         State::Plain if hovered => (Tone::Hover, Tone::Text),
         State::Plain => (Tone::Button, Tone::Text),
      };
      self.shapes.push(Shape {
         area,
         fill,
         border: Some((if state == State::Off { Tone::Button } else { Tone::Border }, 1.0)),
         round: 8.0,
         text: Some((label.to_owned(), tone, 12.5, 550.0, Align::Center)),
         cursor: if state == State::Off { Cursor::Arrow } else { Cursor::Point },
      });
      self.hits.push((area, if state == State::Off { Act::Nothing } else { act }));
   }

   pub fn act(&self, point: Point) -> Option<Act> {
      self.hits.iter().rev().find(|(area, _)| area.holds(point)).map(|(_, act)| *act)
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
   Plain,
   On,
   Main,
   Off,
}

const fn when(on: bool) -> State {
   if on { State::On } else { State::Plain }
}

const fn usable(yes: bool) -> State {
   if yes { State::Plain } else { State::Off }
}

#[expect(clippy::cast_precision_loss, reason = "labels are a few letters long")]
fn width(label: &str) -> f32 {
   (label.len() as f32).mul_add(7.2, 20.0).ceil()
}

fn hidden(work: &Work) -> Vec<ScreenPart> {
   rules::ORDER.into_iter().filter(|&part| work.piece(part).hidden).collect()
}

struct Flow {
   left:  f32,
   right: f32,
   next:  Point,
}

impl Flow {
   const fn new(left: f32, right: f32, top: f32) -> Self {
      Self {
         left,
         right,
         next: [left, top],
      }
   }

   fn take(&mut self, wide: f32) -> Rect {
      if self.next[0] + wide > self.right && self.next[0] > self.left {
         self.next = [self.left, self.next[1] + ROW + GAP];
      }
      let area = rect(self.next[0], self.next[1], wide, ROW);
      self.next[0] += wide + GAP;
      area
   }

   fn bottom(&self) -> f32 {
      self.next[1] + ROW
   }
}

fn hidden_flow(left: f32, top: f32, hidden: &[ScreenPart]) -> (Vec<(ScreenPart, String, Rect)>, f32) {
   let mut flow = Flow::new(left + PAD + LABEL, left + TOOLS_WIDE - PAD, top);
   let chips = hidden
      .iter()
      .map(|&part| {
         let label = format!("Show {}", rules::name(part).to_lowercase());
         let area = flow.take(width(&label));
         (part, label, area)
      })
      .collect();
   (chips, flow.bottom())
}

pub fn tools_size(work: &Work) -> [f32; 2] {
   let base = 2.0f32.mul_add(PAD, 2.0f32.mul_add(ROW, GAP)) + GAP + 2.0 * HINT;
   let hidden = hidden(work);
   let more = if hidden.is_empty() {
      0.0
   } else {
      hidden_flow(0.0, 0.0, &hidden).1 + GAP
   };
   [TOOLS_WIDE, base + more]
}

pub fn card_size(work: &Work, part: ScreenPart) -> [f32; 2] {
   let rows: u8 = match (work.piece(part).hidden, work.piece(part).place) {
      (true, _) => 1,
      (false, ScreenPlace::Free(_)) => 7,
      (false, _) if edge_of(work.piece(part)).is_some() => 5 + u8::from(rules::in_order(part)),
      (false, _) => 4,
   };
   let rows = f32::from(rows);
   [CARD_WIDE, 2.0f32.mul_add(PAD, rows.mul_add(ROW + GAP, -GAP))]
}

pub fn clamp(point: Point, size: [f32; 2], window: [f32; 2]) -> Point {
   let side = |at: f32, size: f32, room: f32| at.clamp(4.0, (room - size - 4.0).max(4.0));
   [side(point[0], size[0], window[0]), side(point[1], size[1], window[1])]
}

pub fn card_place(own: Rect, size: [f32; 2], tools: Rect, window: [f32; 2]) -> Point {
   const AWAY: f32 = 14.0;
   let middle = [
      own.left + (own.wide - size[0]) / 2.0,
      own.top + (own.tall - size[1]) / 2.0,
   ];
   let tries = [
      [middle[0], own.bottom() + AWAY],
      [middle[0], own.top - size[1] - AWAY],
      [own.right() + AWAY, middle[1]],
      [own.left - size[0] - AWAY, middle[1]],
      [own.right() + AWAY, own.top + AWAY],
      [own.left - size[0] - AWAY, own.top + AWAY],
      [own.right() + AWAY, own.bottom() - size[1] - AWAY],
      [own.left - size[0] - AWAY, own.bottom() - size[1] - AWAY],
      [middle[0], own.top + AWAY],
      [middle[0], own.bottom() - size[1] - AWAY],
   ];
   let covers = |point: Point| {
      let area = rect(point[0], point[1], size[0], size[1]);
      let strict = !area.overlaps(&own);
      (!area.overlaps(&tools), strict)
   };
   let placed = tries.map(|point| clamp(point, size, window));
   placed
      .into_iter()
      .find(|&point| covers(point) == (true, true))
      .or_else(|| placed.into_iter().find(|&point| covers(point).0))
      .unwrap_or_else(|| {
         let beside = if tools.left > window[0] - tools.right() { 0.0 } else { window[0] };
         clamp([beside, middle[1]], size, window)
      })
}

pub fn scene(view: &View<'_>) -> Scene {
   let mut scene = Scene::default();
   scene.shape(rect(0.0, 0.0, view.window[0], view.window[1]), Tone::Shade, None, 0.0);
   areas(&mut scene, view);
   if let Some(drop) = view.drop {
      dropping(&mut scene, drop, view.window);
   }
   for line in view.lines {
      guide(&mut scene, *line, view.window);
   }
   if view.drop.is_none() && !view.pulling {
      if let Some(part) = view.chosen {
         handles(&mut scene, view, part);
         card(&mut scene, view, part);
      }
      tools(&mut scene, view);
   }
   scene
}

fn areas(scene: &mut Scene, view: &View<'_>) {
   let mut shown = rules::ORDER
      .into_iter()
      .filter_map(|part| view.rects[at(part)].map(|area| (part, area)))
      .filter(|(part, _)| !view.work.piece(*part).hidden)
      .collect::<Vec<_>>();
   shown.sort_by(|(_, a), (_, b)| (b.wide * b.tall).total_cmp(&(a.wide * a.tall)));
   for &(part, area) in &shown {
      let chosen = view.chosen == Some(part);
      let hovered = view.hover == Some(Act::Move(part));
      let fill = if chosen {
         Tone::AccentSoft
      } else if hovered {
         Tone::AccentFaint
      } else {
         Tone::None
      };
      let frame = rect(area.left + 1.0, area.top + 1.0, area.wide - 2.0, area.tall - 2.0);
      scene.shape(
         frame,
         fill,
         Some((Tone::Accent, if chosen { 2.5 } else { 1.5 })),
         8.0f32.min(area.tall / 3.0),
      );
      scene.hit(area, Act::Move(part), Cursor::Grab);
   }
   for &(part, area) in &shown {
      let label = rules::name(part);
      let wide = width(label).min(area.wide - 4.0).max(24.0);
      let tall = 22.0f32.min(area.tall - 4.0);
      let size = if wide < width(label) { 10.5 } else { 12.5 };
      let mut middle = area.top + (area.tall - tall) / 2.0;
      if part == ScreenPart::Chat && area.tall > 200.0 {
         middle = area.top + area.tall * 0.25;
      }
      let pill = rect(area.left + (area.wide - wide) / 2.0, middle, wide, tall);
      let chosen = view.chosen == Some(part);
      scene.shapes.push(Shape {
         area:   pill,
         fill:   if chosen { Tone::Accent } else { Tone::Card },
         border: Some((Tone::Border, 1.0)),
         round:  7.0,
         text:   Some((
            label.to_owned(),
            if chosen { Tone::OnAccent } else { Tone::Text },
            size,
            600.0,
            Align::Center,
         )),
         cursor: Cursor::Grab,
      });
      scene.hits.push((pill, Act::Move(part)));
   }
}

fn handles(scene: &mut Scene, view: &View<'_>, part: ScreenPart) {
   let piece = view.work.piece(part);
   let Some(own) = view.rects[at(part)].filter(|_| !piece.hidden) else {
      return;
   };
   let mut grips = rules::grips(piece);
   grips.sort_by_key(|grip| grip.x != 0 && grip.y != 0);
   for grip in grips {
      let place = |side: i8, start: f32, full: f32| match side {
         -1 => start,
         1 => start + full,
         _ => start + full / 2.0,
      };
      let x = place(grip.x, own.left, own.wide).clamp(HANDLE / 2.0, view.window[0] - HANDLE / 2.0);
      let y = place(grip.y, own.top, own.tall).clamp(HANDLE / 2.0, view.window[1] - HANDLE / 2.0);
      let (shown, reach, cursor) = match (grip.x, grip.y) {
         (_, 0) => (
            rect(x - 4.0, y - 18.0, 8.0, 36.0),
            rect(x - REACH, own.top, 2.0 * REACH, own.tall),
            Cursor::Across,
         ),
         (0, _) => (
            rect(x - 18.0, y - 4.0, 36.0, 8.0),
            rect(own.left, y - REACH, own.wide, 2.0 * REACH),
            Cursor::Down,
         ),
         (across, down) => (
            rect(x - HANDLE / 2.0, y - HANDLE / 2.0, HANDLE, HANDLE),
            rect(x - 2.0 * REACH, y - 2.0 * REACH, 4.0 * REACH, 4.0 * REACH),
            if across == down { Cursor::Falling } else { Cursor::Rising },
         ),
      };
      let act = Act::Resize(part, grip);
      let fill = if view.hover == Some(act) { Tone::Accent } else { Tone::OnAccent };
      scene.shape(shown, fill, Some((Tone::Accent, 2.0)), 4.0);
      scene.hit(reach, act, cursor);
   }
}

fn dropping(scene: &mut Scene, drop: &Drop, window: [f32; 2]) {
   for zone in &drop.zones {
      let active = drop.zone == Some(*zone);
      let area = if zone.after.is_some() && !active {
         quiet(zone, window)
      } else {
         zone.area
      };
      scene.shape(
         rect(area.left + 2.0, area.top + 2.0, area.wide - 4.0, area.tall - 4.0),
         if active { Tone::Accent } else { Tone::AccentSoft },
         None,
         4.0,
      );
   }
   scene.shape(drop.ghost, Tone::AccentSoft, Some((Tone::Accent, 3.0)), 10.0);
   let label = drop.zone.map_or_else(
      || format!("{}: place freely", rules::name(drop.part)),
      |zone| format!("{}: {}", rules::name(drop.part), zone.label()),
   );
   let wide = width(&label);
   let at = clamp(
      [
         drop.ghost.left + (drop.ghost.wide - wide) / 2.0,
         drop.ghost.top + (drop.ghost.tall - 26.0) / 2.0,
      ],
      [wide, 26.0],
      window,
   );
   scene.shapes.push(Shape {
      area:   rect(at[0], at[1], wide, 26.0),
      fill:   Tone::Accent,
      border: None,
      round:  8.0,
      text:   Some((label, Tone::OnAccent, 12.5, 600.0, Align::Center)),
      cursor: Cursor::Arrow,
   });
}

fn quiet(zone: &Zone, window: [f32; 2]) -> Rect {
   const THICK: f32 = 10.0;
   const MARGIN: f32 = rules::LANES + 6.0;
   let area = zone.area;
   if upright(zone.edge) {
      let top = area.top.max(MARGIN);
      let left = area.left + (area.wide - THICK) / 2.0;
      rect(left, top, THICK, (area.bottom().min(window[1] - MARGIN) - top).max(4.0))
   } else {
      let left = area.left.max(MARGIN);
      let top = area.top + (area.tall - THICK) / 2.0;
      rect(left, top, (area.right().min(window[0] - MARGIN) - left).max(4.0), THICK)
   }
}

fn guide(scene: &mut Scene, line: Line, [wide, tall]: [f32; 2]) {
   let area = match line {
      Line::Upright(x) => rect((x - 1.0).clamp(0.0, wide - 2.0), 0.0, 2.0, tall),
      Line::Flat(y) => rect(0.0, (y - 1.0).clamp(0.0, tall - 2.0), wide, 2.0),
   };
   scene.shape(area, Tone::Accent, None, 0.0);
}

fn tools(scene: &mut Scene, view: &View<'_>) {
   let [left, top] = view.tools;
   let size = tools_size(view.work);
   let own = rect(left, top, size[0], size[1]);
   scene.shape(own, Tone::Card, Some((Tone::Border, 1.0)), 14.0);
   scene.hit(own, Act::MoveTools, Cursor::Grab);
   let mut y = top + PAD;
   let title = rect(left + PAD + 2.0, y, 130.0, ROW);
   scene.text(title, "Edit layout", Tone::Text, 15.0, 700.0, Align::Left);
   let buttons = [
      ("Undo", Press::Undo, usable(view.work.can_undo())),
      ("Redo", Press::Redo, usable(view.work.can_redo())),
      (
         if view.snaps { "Snap on" } else { "Snap off" },
         Press::Snap,
         when(view.snaps),
      ),
      ("Reset all", Press::ResetAll, State::Plain),
      ("Cancel", Press::Cancel, State::Plain),
      ("Done", Press::Done, State::Main),
   ];
   let mut x = own.right() - PAD;
   for (label, press, state) in buttons.into_iter().rev() {
      let wide = width(label);
      x -= wide;
      scene.button(view, rect(x, y, wide, ROW), label, press, state);
      x -= GAP;
   }
   y += ROW + GAP;
   let names = rules::ORDER.map(rules::name);
   let used = names.iter().map(|label| width(label)).sum::<f32>();
   let spare = ((size[0] - 2.0 * PAD - 6.0 * GAP - used) / 7.0).min(0.0);
   let mut x = left + PAD;
   for (part, label) in rules::ORDER.into_iter().zip(names) {
      let wide = width(label) + spare;
      let state = when(view.chosen == Some(part));
      scene.button(view, rect(x, y, wide, ROW), label, Press::Pick(part), state);
      x += wide + GAP;
   }
   y += ROW + GAP;
   let hidden = hidden(view.work);
   if !hidden.is_empty() {
      let label = rect(left + PAD + 2.0, y, LABEL, ROW);
      scene.text(label, "Hidden", Tone::Muted, 12.5, 550.0, Align::Left);
      let (chips, bottom) = hidden_flow(left, y, &hidden);
      for (part, label, area) in chips {
         scene.button(view, area, &label, Press::Show(part), State::Plain);
      }
      y = bottom + GAP;
   }
   let hints = if view.chosen.is_some_and(|part| !view.work.piece(part).hidden) {
      [
         "Drag the area to move it. Drag a handle to change its size.",
         "Arrow keys move or resize it. Shift makes bigger steps, Alt turns snapping off.",
      ]
   } else {
      [
         "Click an area or its name to select it.",
         "Drag an area to a window edge to dock it, or drop it anywhere.",
      ]
   };
   for hint in hints {
      let line = rect(left + PAD + 2.0, y, size[0] - 2.0 * PAD, HINT);
      scene.text(line, hint, Tone::Muted, 12.0, 450.0, Align::Left);
      y += HINT;
   }
}

fn split(left: f32, top: f32, count: u8) -> impl Iterator<Item = Rect> {
   let room = 2.0f32.mul_add(-PAD, CARD_WIDE) - LABEL;
   let wide = (f32::from(count - 1).mul_add(-GAP, room)) / f32::from(count);
   (0..count).map(move |index| {
      let x = f32::from(index).mul_add(wide + GAP, left + PAD + LABEL);
      rect(x, top, wide, ROW)
   })
}

fn card(scene: &mut Scene, view: &View<'_>, part: ScreenPart) {
   let piece = view.work.piece(part);
   let [left, top] = view.card;
   let size = card_size(view.work, part);
   let own = rect(left, top, size[0], size[1]);
   scene.shape(own, Tone::Card, Some((Tone::Border, 1.0)), 14.0);
   scene.hit(own, Act::MoveCard, Cursor::Grab);
   let mut y = top + PAD;
   let title = rect(left + PAD + 2.0, y, 140.0, ROW);
   scene.text(title, rules::name(part), Tone::Text, 14.0, 700.0, Align::Left);
   let mut x = own.right() - PAD;
   let shown = if piece.hidden {
      ("Show", Press::Show(part))
   } else {
      ("Hide", Press::Hide(part))
   };
   for (label, press) in [("Reset area", Press::Reset(part)), shown] {
      let wide = width(label);
      x -= wide;
      scene.button(view, rect(x, y, wide, ROW), label, press, State::Plain);
      x -= GAP;
   }
   if piece.hidden {
      return;
   }
   let mut row = |scene: &mut Scene, label: &str| {
      y += ROW + GAP;
      let area = rect(left + PAD + 2.0, y, LABEL, ROW);
      scene.text(area, label, Tone::Muted, 12.5, 550.0, Align::Left);
      y
   };
   let free = matches!(piece.place, ScreenPlace::Free(_));
   let edge = edge_of(piece);
   let y = row(scene, "Dock");
   let edges = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];
   let mut cells = split(left, y, 5);
   for (chosen, area) in edges.into_iter().zip(&mut cells) {
      let state = if rules::can_dock(part, chosen) {
         when(edge == Some(chosen))
      } else {
         State::Off
      };
      scene.button(view, area, edge_name(chosen), Press::Dock(part, chosen), state);
   }
   if let Some(area) = cells.next() {
      scene.button(view, area, "Free", Press::Free(part), when(free));
   }
   if free {
      let y = row(scene, "Across");
      for (index, (label, area)) in (0..).zip(["Left", "Center", "Right"].into_iter().zip(split(left, y, 3))) {
         scene.button(view, area, label, Press::Align(part, false, index), State::Plain);
      }
      let y = row(scene, "Down");
      for (index, (label, area)) in (0..).zip(["Top", "Middle", "Bottom"].into_iter().zip(split(left, y, 3))) {
         scene.button(view, area, label, Press::Align(part, true, index), State::Plain);
      }
   }
   if let Some(edge) = edge {
      let held = match piece.place {
         ScreenPlace::Docked(dock) => dock.hold,
         _ => Hold::Fill,
      };
      let y = row(scene, "Along");
      let holds = [Hold::Start, Hold::Center, Hold::End, Hold::Fill];
      for (hold, area) in holds.into_iter().zip(split(left, y, 4)) {
         let label = if hold == Hold::Fill { "Whole" } else { hold_name(edge, hold) };
         scene.button(view, area, label, Press::Hold(part, hold), when(held == hold));
      }
      if rules::in_order(part) {
         let y = row(scene, "Order");
         let labels = [
            ("Further out", Press::Outer(part), view.work.neighbour(part, true)),
            ("Further in", Press::Inner(part), view.work.neighbour(part, false)),
         ];
         for ((label, press, next), area) in labels.into_iter().zip(split(left, y, 2)) {
            scene.button(view, area, label, press, usable(next.is_some()));
         }
      }
   }
   let shown = view.rects[at(part)];
   let y = row(scene, "Size");
   let measures = [
      (Measure::Wide, "W", shown.map(|own| own.wide)),
      (Measure::Tall, "H", shown.map(|own| own.tall)),
   ];
   numbers(scene, view, part, [left, y], measures);
   if free {
      let y = row(scene, "Place");
      let measures = [
         (Measure::Left, "X", shown.map(|own| own.left)),
         (Measure::Top, "Y", shown.map(|own| own.top)),
      ];
      numbers(scene, view, part, [left, y], measures);
   }
   let y = row(scene, "Corners");
   let value = piece.round.map_or_else(|| "As in Discord".to_owned(), |round| format!("{round:.0} px"));
   let cell = split(left, y, 1).next().unwrap_or_default();
   stepper(scene, view, part, Measure::Round, cell, &value);
}

fn numbers(
   scene: &mut Scene,
   view: &View<'_>,
   part: ScreenPart,
   [left, top]: Point,
   measures: [(Measure, &str, Option<f32>); 2],
) {
   for ((measure, short, value), area) in measures.into_iter().zip(split(left, top, 2)) {
      let value = value.map_or_else(|| format!("{short} –"), |value| format!("{short} {value:.0}"));
      stepper(scene, view, part, measure, area, &value);
   }
}

fn stepper(scene: &mut Scene, view: &View<'_>, part: ScreenPart, measure: Measure, area: Rect, value: &str) {
   let state = usable(view.work.can(part, measure));
   let less = rect(area.left, area.top, ROW, ROW);
   let more = rect(area.right() - ROW, area.top, ROW, ROW);
   scene.button(view, less, "−", Press::Less(part, measure), state);
   scene.button(view, more, "+", Press::More(part, measure), state);
   let middle = rect(less.right(), area.top, area.wide - 2.0 * ROW, ROW);
   let tone = if state == State::Off { Tone::Muted } else { Tone::Text };
   scene.text(middle, value, tone, 12.5, 550.0, Align::Center);
}

#[cfg(test)]
mod tests {
   use phoenix_runtime::ScreenPiece;

   use super::*;

   const WINDOW: [f32; 2] = [1341.0, 873.0];

   fn shown(work: &Work, chosen: Option<ScreenPart>, check: impl FnOnce(&Scene)) {
      let rects = rules::guess(&work.pieces, WINDOW);
      let size = tools_size(work);
      let tools = clamp([370.0, 500.0], size, WINDOW);
      let card = chosen.map_or([0.0; 2], |part| {
         let own = rects[at(part)].unwrap_or_default();
         card_place(own, card_size(work, part), rect(tools[0], tools[1], size[0], size[1]), WINDOW)
      });
      check(&scene(&View {
         work,
         rects: &rects,
         window: WINDOW,
         chosen,
         hover: None,
         snaps: true,
         tools,
         card,
         drop: None,
         lines: &[],
         pulling: false,
      }));
   }

   fn presses(scene: &Scene) -> Vec<(Rect, Press)> {
      scene
         .hits
         .iter()
         .filter_map(|(area, act)| match act {
            Act::Press(press) => Some((*area, *press)),
            _ => None,
         })
         .collect()
   }

   fn variants() -> Vec<Work> {
      let mut all = vec![Work::new(&[])];
      for part in ScreenPart::ALL {
         for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            let mut work = Work::new(&[]);
            work.dock(part, edge, WINDOW);
            work.hold(part, Hold::Center, WINDOW);
            all.push(work);
         }
         let mut work = Work::new(&[]);
         work.free(part, rect(300.0, 200.0, 400.0, 300.0), WINDOW);
         all.push(work);
      }
      let mut work = Work::new(&[]);
      for part in ScreenPart::ALL {
         work.hide(part, true);
      }
      all.push(work);
      all
   }

   #[test]
   fn every_button_can_be_reached() {
      for work in variants() {
         for chosen in std::iter::once(None).chain(ScreenPart::ALL.map(Some)) {
            shown(&work, chosen, |scene| {
               for (area, press) in presses(scene) {
                  let middle = [area.left + area.wide / 2.0, area.top + area.tall / 2.0];
                  assert_eq!(scene.act(middle), Some(Act::Press(press)), "{chosen:?} {:?}", work.pieces);
                  assert!(area.left >= 0.0 && area.top >= 0.0);
                  assert!(area.right() <= WINDOW[0] && area.bottom() <= WINDOW[1]);
               }
            });
         }
      }
   }

   #[test]
   fn every_area_can_be_grabbed_without_a_card() {
      for work in variants().into_iter().take(1) {
         shown(&work, None, |scene| {
            for part in ScreenPart::ALL {
               assert!(scene.hits.iter().any(|(area, act)| {
                  *act == Act::Move(part)
                     && scene.act([area.left + 3.0, area.top + 3.0]) == Some(Act::Move(part))
               }));
            }
         });
      }
   }

   #[test]
   fn hidden_areas_can_come_back() {
      let work = Work::new(&[ScreenPiece {
         hidden: true,
         ..Work::new(&[]).piece(ScreenPart::Members).clone()
      }]);
      shown(&work, None, |scene| {
         let found = presses(scene);
         assert!(found.iter().any(|(_, press)| *press == Press::Show(ScreenPart::Members)));
         assert!(scene.hits.iter().all(|(_, act)| *act != Act::Move(ScreenPart::Members)));
      });
   }

   #[test]
   fn the_handles_of_the_chosen_area_win() {
      let work = Work::new(&[]);
      shown(&work, Some(ScreenPart::Channels), |scene| {
         let grip = Grip { x: 1, y: 0 };
         assert_eq!(scene.act([338.0, 700.0]), Some(Act::Resize(ScreenPart::Channels, grip)));
      });
   }
}
