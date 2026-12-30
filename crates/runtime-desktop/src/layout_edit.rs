use std::{
   ffi::c_void,
   sync::{
      Condvar,
      Mutex,
      MutexGuard,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   ScreenPart,
   ScreenPiece,
   ScreenPlace,
};

mod draw;
mod input;
mod rules;
mod scene;

use rules::{
   Grip,
   Line,
   Point,
   Pull,
   Rects,
   Work,
   at,
   rect,
};
use scene::{
   Act,
   Drop,
   Press,
   Scene,
   View,
};

use crate::{
   gpui::BareBox,
   layout::{
      self,
      Rect,
   },
   modal,
};

const PLUGIN: &str = "theme-studio";
const FRAME: Duration = Duration::from_millis(16);
const LOOK: Duration = Duration::from_millis(250);
const SETTLE: u64 = 400;
const APPEAR: Duration = Duration::from_secs(4);
const AFTER: [Duration; 2] = [Duration::from_millis(60), Duration::from_millis(220)];
const BEGIN: f32 = 4.0;
const STEP: f32 = 10.0;
const ROUND_STEP: f32 = 2.0;

#[cfg_attr(
   not(windows),
   expect(dead_code, reason = "only the Windows hook hands over every key")
)]
pub enum Key {
   Escape,
   Next(bool),
   Arrow(Point),
   Undo,
   Redo,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
   Done,
   Cancel,
}

struct Held {
   act:    Act,
   from:   Point,
   start:  Rect,
   before: Vec<ScreenPiece>,
   began:  bool,
}

struct Editor {
   work:    Work,
   rects:   Rects,
   window:  [f32; 2],
   chosen:  Option<ScreenPart>,
   hover:   Option<Act>,
   snaps:   bool,
   tools:   Option<Point>,
   card:    Option<Point>,
   held:    Option<Held>,
   drop:    Option<Drop>,
   lines:   Vec<Line>,
   scene:   Scene,
   pointer: Option<Point>,
   alt:     bool,
   end:     Option<End>,
   drawn:   bool,
   failed:  bool,
   redraw:  bool,
}

static OPEN: AtomicBool = AtomicBool::new(false);
static EDITOR: Mutex<Option<Editor>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();

pub fn is_open() -> bool {
   OPEN.load(Ordering::Acquire)
}

fn editor() -> MutexGuard<'static, Option<Editor>> {
   EDITOR.lock().unwrap_or_else(PoisonError::into_inner)
}

fn change(change: impl FnOnce(&mut Editor)) {
   let mut held = editor();
   if let Some(editor) = held.as_mut().filter(|editor| editor.end.is_none()) {
      change(editor);
      editor.redraw = true;
   }
   drop(held);
   WAKE.notify_all();
}

struct Opened;

impl std::ops::Drop for Opened {
   fn drop(&mut self) {
      input::stop();
      *editor() = None;
      OPEN.store(false, Ordering::Release);
      modal::redraw_overlays();
   }
}

pub fn edit(pieces: &[ScreenPiece]) -> Result<Option<Vec<ScreenPiece>>, String> {
   if !modal::hooked() {
      return Err("The layout editor can't be shown in this version of Discord.".to_owned());
   }
   if OPEN.swap(true, Ordering::AcqRel) {
      return Err("The layout editor is already open.".to_owned());
   }
   let opened = Opened;
   let work = Work::new(pieces);
   layout::set(&work.pieces);
   *editor() = Some(Editor::new(work));
   let ended = follow();
   drop(opened);
   match ended {
      Ended::Done(made) => Ok(Some(made)),
      Ended::Cancelled => {
         layout::set(pieces);
         Ok(None)
      },
      Ended::TurnedOff => {
         layout::set(&[]);
         Ok(None)
      },
      Ended::Failed(why) => {
         layout::set(pieces);
         Err(why.to_owned())
      },
   }
}

enum Ended {
   Done(Vec<ScreenPiece>),
   Cancelled,
   TurnedOff,
   Failed(&'static str),
}

fn was_switched_off(was_on: bool) -> bool {
   was_on && !plugin_on()
}

fn plugin_on() -> bool {
   phoenix_runtime::plugins()
      .iter()
      .any(|plugin| plugin.name == PLUGIN && plugin.state.is_on())
}

fn follow() -> Ended {
   let was_on = plugin_on();
   let opened = Instant::now();
   let opened_ms = crate::gpui::millis_now();
   let mut applied = editor()
      .as_ref()
      .map(|editor| editor.work.pieces.clone())
      .unwrap_or_default();
   let mut looked = Instant::now();
   let mut again = AFTER.map(|after| opened + after).to_vec();
   loop {
      let held = editor();
      let waits = |held: &mut Option<Editor>| {
         held
            .as_ref()
            .is_some_and(|editor| editor.end.is_none() && !editor.redraw && !editor.failed)
      };
      let nap = if again.is_empty() { LOOK } else { FRAME * 2 };
      let (mut held, _) = WAKE
         .wait_timeout_while(held, nap, waits)
         .unwrap_or_else(PoisonError::into_inner);
      let Some(editor) = held.as_mut() else {
         return Ended::Cancelled;
      };
      let mut redraw = std::mem::take(&mut editor.redraw);
      let (end, failed, drawn) = (editor.end, editor.failed, editor.drawn);
      let pieces = editor.work.pieces.clone();
      let (rects, window) = (editor.rects, editor.window);
      drop(held);
      if layout::pieces().is_empty() {
         return Ended::TurnedOff;
      }
      match end {
         Some(End::Done) => {
            layout::set(&pieces);
            return Ended::Done(pieces);
         },
         Some(End::Cancel) => return Ended::Cancelled,
         None => {},
      }
      if failed || !drawn && opened.elapsed() > APPEAR {
         return Ended::Failed(
            "The layout editor could not be shown. Open Discord's main window and try again.",
         );
      }
      if modal::settings_drawn_after(opened_ms + SETTLE) {
         return Ended::Failed(
            "Close Discord's settings first, then open the layout editor again.",
         );
      }
      let now = Instant::now();
      if pieces != applied {
         layout::set(&pieces);
         applied = pieces;
         again = AFTER.map(|after| now + after).to_vec();
         redraw = true;
      }
      let due = again.len();
      again.retain(|at| *at > now);
      redraw |= again.len() != due;
      if looked.elapsed() >= LOOK {
         looked = now;
         if was_switched_off(was_on) {
            return Ended::TurnedOff;
         }
         redraw |= !drawn || measured(&applied, window) != (rects, window);
      }
      if redraw {
         modal::redraw_overlays();
         std::thread::sleep(FRAME);
      }
   }
}

fn measured(pieces: &[ScreenPiece], last: [f32; 2]) -> (Rects, [f32; 2]) {
   let given = layout::size_of_window();
   let window = if given[0] > 1.0 && given[1] > 1.0 {
      given
   } else {
      input::size_of_window().unwrap_or(last)
   };
   let mut rects = Rects::default();
   for part in ScreenPart::ALL {
      rects[at(part)] = layout::rect_of(part);
   }
   if rects.iter().all(Option::is_none) {
      rects = rules::guess(pieces, window);
   }
   (rects, window)
}

pub fn overlay(window: *mut c_void, app: *mut c_void) -> Option<BareBox> {
   if !is_open() {
      return None;
   }
   let hooked = input::start();
   let mut held = editor();
   let editor = held.as_mut().filter(|editor| editor.end.is_none())?;
   editor.measure();
   editor.draw();
   let layer = draw::layer(&editor.scene, !hooked);
   editor.drawn |= layer.is_some();
   editor.failed = layer.is_none();
   let failed = editor.failed;
   drop(held);
   if failed {
      WAKE.notify_all();
   } else if !hooked {
      modal::register_escape("velacord-layout", window, app);
   }
   layer
}

pub fn escape() -> bool {
   let open = is_open();
   if open {
      key(Key::Escape, false, false);
   }
   open
}

#[cfg(windows)]
pub fn pointer_down(point: Point) {
   change(|editor| {
      editor.pointer = Some(point);
      let act = editor.scene.act(point);
      editor.down(act, Some(point));
   });
}

fn press_at(index: usize) {
   change(|editor| {
      let act = editor.scene.hits.get(index).map(|(_, act)| *act);
      let point = editor.pointer;
      editor.down(act, point);
   });
}

fn watch(point: Point, held: bool) {
   pointer_moved(point, held, false);
}

pub fn pointer_moved(point: Point, pressed: bool, alt: bool) -> bool {
   let mut held = editor();
   let Some(editor) = held.as_mut().filter(|editor| editor.end.is_none()) else {
      return false;
   };
   editor.pointer = Some(point);
   editor.alt = alt;
   let dragging = editor.held.is_some();
   if dragging {
      if pressed {
         editor.drag(point);
      } else {
         editor.up();
      }
      editor.redraw = true;
   } else {
      let hover = editor.scene.act(point);
      if hover != editor.hover {
         editor.hover = hover;
         editor.redraw = true;
      }
   }
   let redraw = editor.redraw;
   drop(held);
   if redraw {
      WAKE.notify_all();
   }
   dragging
}

#[cfg(windows)]
pub fn pointer_up() {
   change(Editor::up);
}

pub fn key(key: Key, shift: bool, control: bool) {
   change(|editor| editor.key(key, shift, control));
}

impl Editor {
   fn new(work: Work) -> Self {
      Self {
         work,
         rects: Rects::default(),
         window: [0.0; 2],
         chosen: None,
         hover: None,
         snaps: true,
         tools: None,
         card: None,
         held: None,
         drop: None,
         lines: Vec::new(),
         scene: Scene::default(),
         pointer: None,
         alt: false,
         end: None,
         drawn: false,
         failed: false,
         redraw: true,
      }
   }

   fn measure(&mut self) {
      (self.rects, self.window) = measured(&self.work.pieces, self.window);
   }

   fn tools_area(&self) -> Rect {
      let size = scene::tools_size(&self.work);
      let wanted = self.tools.unwrap_or_else(|| {
         let chat = self.rects[at(ScreenPart::Chat)]
            .unwrap_or_else(|| rect(0.0, 0.0, self.window[0], self.window[1]));
         [
            chat.left + (chat.wide - size[0]) / 2.0,
            chat.tall.mul_add(0.45, chat.top),
         ]
      });
      let [left, top] = scene::clamp(wanted, size, self.window);
      rect(left, top, size[0], size[1])
   }

   fn area(&self, part: ScreenPart) -> Rect {
      self.rects[at(part)]
         .or_else(|| expected(&self.work.pieces, self.window, part))
         .unwrap_or_else(|| rect(self.window[0] / 4.0, self.window[1] / 4.0, 300.0, 200.0))
   }

   fn draw(&mut self) {
      let tools = self.tools_area();
      self.tools.get_or_insert([tools.left, tools.top]);
      let mut card = [0.0; 2];
      if let Some(part) = self.chosen {
         let size = scene::card_size(&self.work, part);
         let wanted = self
            .card
            .unwrap_or_else(|| scene::card_place(self.area(part), size, tools, self.window));
         card = scene::clamp(wanted, size, self.window);
         self.card = Some(card);
      }
      let pulling = self
         .held
         .as_ref()
         .is_some_and(|held| held.began && matches!(held.act, Act::Resize(..)));
      self.scene = scene::scene(&View {
         work: &self.work,
         rects: &self.rects,
         window: self.window,
         chosen: self.chosen,
         hover: self.hover,
         snaps: self.snaps,
         tools: [tools.left, tools.top],
         card,
         drop: self.drop.as_ref(),
         lines: &self.lines,
         pulling,
      });
   }

   fn choose(&mut self, part: Option<ScreenPart>) {
      if self.chosen != part {
         self.chosen = part;
         self.card = None;
      }
   }

   fn down(&mut self, act: Option<Act>, point: Option<Point>) {
      self.held = None;
      let Some(act) = act else {
         self.choose(None);
         return;
      };
      let start = match act {
         Act::Nothing => return,
         Act::Press(press) => {
            self.press(press);
            return;
         },
         Act::Move(part) | Act::Resize(part, _) => {
            self.choose(Some(part));
            self.area(part)
         },
         Act::MoveTools => self.tools_area(),
         Act::MoveCard => {
            self
               .card
               .map_or_else(Rect::default, |[left, top]| rect(left, top, 0.0, 0.0))
         },
      };
      if let Some(from) = point {
         self.held = Some(Held {
            act,
            from,
            start,
            before: self.work.pieces.clone(),
            began: false,
         });
      }
   }

   fn drag(&mut self, point: Point) {
      let Some(held) = self.held.as_mut() else {
         return;
      };
      let by = [point[0] - held.from[0], point[1] - held.from[1]];
      if !held.began && by[0].abs().max(by[1].abs()) < BEGIN {
         return;
      }
      held.began = true;
      let (act, start) = (held.act, held.start);
      match act {
         Act::MoveTools => self.tools = Some([start.left + by[0], start.top + by[1]]),
         Act::MoveCard => self.card = Some([start.left + by[0], start.top + by[1]]),
         Act::Move(part) => self.carry(part, start, by, point),
         Act::Resize(part, grip) => self.pull(part, grip, start, by),
         Act::Nothing | Act::Press(_) => {},
      }
   }

   fn carry(&mut self, part: ScreenPart, start: Rect, by: Point, point: Point) {
      let zones = rules::zones(part, &self.work.pieces, &self.rects, self.window);
      let snaps = self.snaps != self.alt;
      let zone = rules::zone_at(&zones, point, self.window);
      let (ghost, lines) = match zone {
         Some(zone) => {
            let pieces = rules::put(&self.work.pieces, part, &zone, self.window);
            let ghost = expected(&pieces, self.window, part).unwrap_or(start);
            (ghost, Vec::new())
         },
         None => {
            let start = carried(
               start,
               self.held.as_ref().map_or(point, |held| held.from),
               self.window,
            );
            rules::moved(part, start, by, snaps, &self.rects, self.window)
         },
      };
      self.lines = lines;
      self.drop = Some(Drop {
         part,
         ghost,
         zone,
         zones,
      });
   }

   fn pull(&mut self, part: ScreenPart, grip: Grip, start: Rect, by: Point) {
      let Some(held) = self.held.as_ref() else {
         return;
      };
      let Some(piece) = held.before.iter().find(|piece| piece.part == part) else {
         return;
      };
      let pull = Pull {
         grip,
         start,
         by,
         snaps: self.snaps != self.alt,
      };
      let (place, lines) = rules::resized(piece, &pull, &self.rects, self.window);
      self.lines = lines;
      self.work.show_place(part, place);
   }

   fn up(&mut self) {
      self.lines.clear();
      let dropped = self.drop.take();
      let Some(held) = self.held.take().filter(|held| held.began) else {
         return;
      };
      match held.act {
         Act::Move(part) => {
            if let Some(dropped) = dropped {
               match dropped.zone {
                  Some(zone) => self.work.put(part, &zone, self.window),
                  None => self.work.free(part, dropped.ghost, self.window),
               }
               self.card = None;
            }
         },
         Act::Resize(..) => {
            self.work.kept(held.before, None);
            self.card = None;
         },
         _ => {},
      }
   }

   fn press(&mut self, press: Press) {
      let window = self.window;
      match press {
         Press::Undo => self.work.undo(),
         Press::Redo => self.work.redo(),
         Press::Snap => self.snaps = !self.snaps,
         Press::ResetAll => self.work.reset_all(),
         Press::Cancel => self.end = Some(End::Cancel),
         Press::Done => self.end = Some(End::Done),
         Press::Pick(part) => {
            let next = (self.chosen != Some(part)).then_some(part);
            self.choose(next);
         },
         Press::Show(part) => {
            self.work.hide(part, false);
            self.choose(Some(part));
         },
         Press::Hide(part) => self.work.hide(part, true),
         Press::Reset(part) => self.work.reset(part),
         Press::Dock(part, edge) => self.work.dock(part, edge, window),
         Press::Free(part) => {
            if !matches!(self.work.piece(part).place, ScreenPlace::Free(_)) {
               self.work.free(part, self.area(part), window);
            }
         },
         Press::Hold(part, hold) => self.work.hold(part, hold, window),
         Press::Align(part, down, index) => self.work.align(part, down, f32::from(index) / 2.0),
         Press::Less(part, measure) => self.nudge(part, measure, -1.0),
         Press::More(part, measure) => self.nudge(part, measure, 1.0),
         Press::Outer(part) => self.work.step(part, true),
         Press::Inner(part) => self.work.step(part, false),
      }
   }

   fn nudge(&mut self, part: ScreenPart, measure: rules::Measure, way: f32) {
      let step = if measure == rules::Measure::Round {
         ROUND_STEP
      } else {
         STEP
      };
      self
         .work
         .nudge(part, measure, way * step, self.area(part), self.window);
   }

   fn key(&mut self, key: Key, shift: bool, control: bool) {
      match key {
         Key::Escape => {
            if let Some(held) = self.held.take().filter(|held| held.began) {
               self.work.pieces = held.before;
               self.drop = None;
               self.lines.clear();
            } else {
               self.end = Some(End::Cancel);
            }
         },
         _ if self.held.as_ref().is_some_and(|held| held.began) => {},
         Key::Undo => self.work.undo(),
         Key::Redo => self.work.redo(),
         Key::Next(back) => {
            let count = rules::ORDER.len();
            let next = match self
               .chosen
               .and_then(|part| rules::ORDER.iter().position(|known| *known == part))
            {
               Some(index) if back => (index + count - 1) % count,
               Some(index) => (index + 1) % count,
               None => 0,
            };
            self.choose(Some(rules::ORDER[next]));
         },
         Key::Arrow([x, y]) => {
            if let Some(part) = self.chosen.filter(|&part| !self.work.piece(part).hidden) {
               let step = if shift { STEP } else { 1.0 };
               self.work.arrow(
                  part,
                  [x * step, y * step],
                  control,
                  self.area(part),
                  self.window,
               );
            }
         },
      }
   }
}

fn expected(pieces: &[ScreenPiece], window: [f32; 2], part: ScreenPart) -> Option<Rect> {
   layout::preview(pieces).map_or_else(
      || rules::guess(pieces, window)[at(part)],
      |solved| solved.rect(part),
   )
}

fn carried(start: Rect, from: Point, window: [f32; 2]) -> Rect {
   let (wide, tall) = (
      start.wide.min(window[0] * 0.7),
      start.tall.min(window[1] * 0.7),
   );
   let keep = |from: f32, start: f32, full: f32, now: f32| {
      let share = if full > 0.0 {
         (from - start) / full
      } else {
         0.5
      };
      share.mul_add(-now, from)
   };
   rect(
      keep(from[0], start.left, start.wide, wide),
      keep(from[1], start.top, start.tall, tall),
      wide,
      tall,
   )
}

#[cfg(test)]
mod tests {
   use phoenix_runtime::{
      Edge,
      Hold,
   };

   use super::*;

   const WINDOW: [f32; 2] = [1341.0, 873.0];

   fn ready() -> Editor {
      let mut editor = Editor::new(Work::new(&[]));
      redraw(&mut editor);
      editor
   }

   fn redraw(editor: &mut Editor) {
      editor.window = WINDOW;
      editor.rects = rules::guess(&editor.work.pieces, WINDOW);
      editor.draw();
   }

   fn swipe(editor: &mut Editor, from: Point, to: Point) {
      let act = editor.scene.act(from);
      editor.down(act, Some(from));
      for step in 1_u8..=10 {
         let share = f32::from(step) / 10.0;
         editor.drag([
            (to[0] - from[0]).mul_add(share, from[0]),
            (to[1] - from[1]).mul_add(share, from[1]),
         ]);
         redraw(editor);
      }
      editor.up();
      redraw(editor);
   }

   #[test]
   fn dragging_the_servers_to_the_bottom_docks_them() {
      let mut editor = ready();
      swipe(&mut editor, [30.0, 300.0], [600.0, 868.0]);
      let place = editor.work.piece(ScreenPart::Servers).place;
      assert!(
         matches!(place, ScreenPlace::Docked(dock) if dock.edge == Edge::Bottom && dock.hold == Hold::Fill)
      );
      let own = editor.rects[at(ScreenPart::Servers)].expect("shown");
      assert_eq!(own.bottom(), 873.0);
      editor.press(Press::Undo);
      assert_eq!(
         editor.work.piece(ScreenPart::Servers).place,
         ScreenPlace::Usual
      );
   }

   #[test]
   fn dropping_in_the_open_places_freely() {
      let mut editor = ready();
      swipe(&mut editor, [1200.0, 300.0], [700.0, 500.0]);
      assert!(matches!(
         editor.work.piece(ScreenPart::Members).place,
         ScreenPlace::Free(_)
      ));
   }

   #[test]
   fn pulling_a_handle_is_one_step_back() {
      let mut editor = ready();
      editor.choose(Some(ScreenPart::Channels));
      redraw(&mut editor);
      swipe(&mut editor, [336.0, 780.0], [390.0, 780.0]);
      assert!(
         matches!(editor.work.piece(ScreenPart::Channels).place, ScreenPlace::Docked(dock) if dock.size > 310.0)
      );
      editor.press(Press::Undo);
      assert!(!editor.work.can_undo());
      assert_eq!(
         editor.work.piece(ScreenPart::Channels).place,
         ScreenPlace::Usual
      );
   }

   #[test]
   fn escape_first_stops_the_drag() {
      let mut editor = ready();
      editor.down(Some(Act::Move(ScreenPart::Members)), Some([1200.0, 300.0]));
      editor.drag([800.0, 400.0]);
      editor.key(Key::Escape, false, false);
      assert!(editor.end.is_none() && editor.drop.is_none());
      assert!(!editor.work.can_undo());
      editor.key(Key::Escape, false, false);
      assert!(editor.end == Some(End::Cancel));
   }

   #[test]
   fn a_click_only_selects() {
      let mut editor = ready();
      swipe(&mut editor, [30.0, 300.0], [31.0, 301.0]);
      assert_eq!(editor.chosen, Some(ScreenPart::Servers));
      assert!(!editor.work.can_undo());
   }
}
