use std::{
   ptr,
   sync::{
      Mutex,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   Dock,
   Edge,
   Hold,
   ScreenPart,
   ScreenPiece,
   ScreenPlace,
   Spot,
};

use crate::{
   arrange::HEADER_HEIGHT,
   gpui::{
      self,
      BareBox,
      ClosureTable,
      append_any,
      bare_box,
      dress_box,
      gpui_px,
   },
   modal,
};

const PARTS: usize = ScreenPart::ALL.len();
const SMALLEST_CHAT: [f32; 2] = [320.0, 240.0];
const SHORTEST_LENGTH: f32 = 2.0;
const WHOLE: f32 = 100.0;
const THIRD: f32 = 100.0 / 3.0;
const ABSOLUTE: u8 = 1;
const SETTLE: Duration = Duration::from_millis(30);
const RESIZE_QUIET: Duration = Duration::from_millis(150);
const SLOTS: usize = PARTS + 3;
const SAME_PX: f32 = 0.5;
const SAME_WINDOW: Duration = Duration::from_secs(1);
const MOST_REDRAWS: u8 = 12;
const CALM: Duration = Duration::from_secs(3);
const FIRST_PAUSE: Duration = Duration::from_secs(5);
const LONGEST_PAUSE: Duration = Duration::from_secs(300);
const MARKER_PX: f32 = 60_000.0;
const MARKER_START: f32 = 1.0;
const MARKER_END: f32 = 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
   pub left: f32,
   pub top:  f32,
   pub wide: f32,
   pub tall: f32,
}

impl Rect {
   pub fn right(&self) -> f32 {
      self.left + self.wide
   }

   pub fn bottom(&self) -> f32 {
      self.top + self.tall
   }

   pub const fn numbers(&self) -> [f32; 4] {
      [self.left, self.top, self.wide, self.tall]
   }

   fn like(&self, other: &Self) -> bool {
      let mut pairs = self.numbers().into_iter().zip(other.numbers());
      pairs.all(|(before, next)| (before - next).abs() <= SAME_PX)
   }

   fn cut(&mut self, edge: Edge, size: f32) -> Self {
      let mut strip = *self;
      match edge {
         Edge::Left => {
            strip.wide = size;
            self.left += size;
            self.wide -= size;
         },
         Edge::Right => {
            strip.left = self.right() - size;
            strip.wide = size;
            self.wide -= size;
         },
         Edge::Top => {
            strip.tall = size;
            self.top += size;
            self.tall -= size;
         },
         Edge::Bottom => {
            strip.top = self.bottom() - size;
            strip.tall = size;
            self.tall -= size;
         },
      }
      strip
   }

   fn within(&self, around: &Self) -> Self {
      let wide = self.wide.min(around.wide);
      let tall = self.tall.min(around.tall);
      Self {
         left: self.left.clamp(around.left, around.right() - wide),
         top: self.top.clamp(around.top, around.bottom() - tall),
         wide,
         tall,
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Usual {
   pub servers:     f32,
   pub servers_bar: f32,
   pub channels:    f32,
   pub members:     f32,
   pub panel:       [f32; 2],
   pub title:       f32,
   pub message:     f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene {
   pub window:   [f32; 2],
   pub usual:    Usual,
   pub servers:  Edge,
   pub channels: Edge,
   pub panel_up: bool,
   pub pane:     Option<Rect>,
   pub present:  [bool; PARTS],
}

fn alike<T>(before: Option<&T>, next: Option<&T>, like: fn(&T, &T) -> bool) -> bool {
   match (before, next) {
      (Some(before), Some(next)) => like(before, next),
      (before, next) => before.is_none() && next.is_none(),
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Solved {
   rects:      [Option<Rect>; PARTS],
   pub middle: Rect,
}

impl Solved {
   pub fn flat(&self) -> bool {
      self
         .rect(ScreenPart::Servers)
         .is_some_and(|bar| bar.wide > bar.tall)
   }

   fn like(&self, other: &Self) -> bool {
      let mut parts = self.rects.iter().zip(&other.rects);
      parts.all(|(before, next)| alike(before.as_ref(), next.as_ref(), Rect::like))
   }

   pub fn rect(&self, part: ScreenPart) -> Option<Rect> {
      self.rects[part as usize]
   }
}

struct Strip {
   edge:  Edge,
   size:  f32,
   least: f32,
   held:  Vec<(ScreenPart, Dock)>,
}

const fn sideways(edge: Edge) -> bool {
   matches!(edge, Edge::Top | Edge::Bottom)
}

const fn finite(value: f32, otherwise: f32) -> f32 {
   if value.is_finite() { value } else { otherwise }
}

pub const fn least(part: ScreenPart) -> [f32; 2] {
   match part {
      ScreenPart::Servers => [48.0, 48.0],
      ScreenPart::Channels | ScreenPart::Members => [160.0, 120.0],
      ScreenPart::Chat => SMALLEST_CHAT,
      ScreenPart::Panel => [220.0, 66.0],
      ScreenPart::TitleBar => [360.0, 32.0],
      ScreenPart::MessageBox => [280.0, 56.0],
   }
}

fn usual_size(part: ScreenPart, edge: Edge, usual: &Usual) -> f32 {
   let flat = sideways(edge);
   match part {
      ScreenPart::Servers if flat => usual.servers_bar,
      ScreenPart::Servers => usual.servers,
      ScreenPart::Channels | ScreenPart::Members if flat => 260.0,
      ScreenPart::Channels => usual.channels,
      ScreenPart::Members => usual.members,
      ScreenPart::Panel => usual.panel[usize::from(flat)],
      ScreenPart::TitleBar => usual.title,
      ScreenPart::MessageBox => usual.message,
      ScreenPart::Chat => {
         if flat {
            400.0
         } else {
            600.0
         }
      },
   }
}

pub fn ordered(pieces: &[ScreenPiece]) -> Vec<ScreenPiece> {
   const CANON: [ScreenPart; PARTS] = [
      ScreenPart::TitleBar,
      ScreenPart::Servers,
      ScreenPart::Channels,
      ScreenPart::Panel,
      ScreenPart::Members,
      ScreenPart::Chat,
      ScreenPart::MessageBox,
   ];
   let rank = |part| CANON.iter().position(|known| *known == part);
   let mut order = Vec::<ScreenPiece>::new();
   for piece in pieces {
      if order.iter().all(|known| known.part != piece.part) {
         order.push(piece.clone());
      }
   }
   for part in CANON {
      if order.iter().any(|known| known.part == part) {
         continue;
      }
      let at = order
         .iter()
         .rposition(|known| rank(known.part) < rank(part))
         .map_or(0, |before| before + 1);
      order.insert(at, ScreenPiece {
         part,
         place: ScreenPlace::Usual,
         hidden: false,
         round: None,
         picture: None,
      });
   }
   if let Some(title) = order
      .iter()
      .position(|piece| piece.part == ScreenPart::TitleBar && piece.place == ScreenPlace::Usual)
   {
      order[..=title].rotate_right(1);
   }
   order
}

fn dock_of(piece: &ScreenPiece, scene: &Scene) -> Option<Dock> {
   let fill = |edge| {
      Some(Dock {
         edge,
         ..Dock::default()
      })
   };
   match piece.place {
      ScreenPlace::Docked(dock) if piece.part == ScreenPart::TitleBar => {
         Some(Dock {
            edge: if matches!(dock.edge, Edge::Bottom | Edge::Right) {
               Edge::Bottom
            } else {
               Edge::Top
            },
            size: 0.0,
            ..dock
         })
      },
      ScreenPlace::Docked(dock) => Some(dock),
      ScreenPlace::Free(_) => None,
      ScreenPlace::Usual => {
         match piece.part {
            ScreenPart::TitleBar => fill(Edge::Top),
            ScreenPart::Servers => fill(scene.servers),
            ScreenPart::Channels => fill(scene.channels),
            _ => None,
         }
      },
   }
}

pub fn solve(pieces: &[ScreenPiece], scene: &Scene) -> Solved {
   let window = Rect {
      left: 0.0,
      top:  0.0,
      wide: finite(scene.window[0], 0.0).max(1.0),
      tall: finite(scene.window[1], 0.0).max(1.0),
   };
   let pieces = ordered(pieces);
   let shown = |piece: &&ScreenPiece| !piece.hidden && scene.present[piece.part as usize];
   let mut strips = Vec::<Strip>::new();
   for piece in pieces.iter().filter(shown) {
      if matches!(piece.part, ScreenPart::Chat | ScreenPart::MessageBox) {
         continue;
      }
      let Some(dock) = dock_of(piece, scene) else {
         continue;
      };
      let across = usize::from(sideways(dock.edge));
      let smallest = least(piece.part)[across];
      let asked = finite(dock.size, 0.0);
      let size = if asked > 0.0 {
         asked
      } else {
         usual_size(piece.part, dock.edge, &scene.usual)
      };
      let size = size.max(smallest);
      if let Some(last) = strips.last_mut()
         && last.edge == dock.edge
         && dock.hold != Hold::Fill
         && last
            .held
            .iter()
            .all(|(_, held)| held.hold != Hold::Fill && held.hold != dock.hold)
      {
         last.size = last.size.max(size);
         last.least = last.least.max(smallest);
         last.held.push((piece.part, dock));
         continue;
      }
      strips.push(Strip {
         edge: dock.edge,
         size,
         least: smallest,
         held: vec![(piece.part, dock)],
      });
   }
   shrink(&mut strips, false, window.wide);
   shrink(&mut strips, true, window.tall);
   let mut solved = Solved::default();
   let mut rest = window;
   for strip in &strips {
      let area = rest.cut(strip.edge, strip.size);
      for (part, rect) in share(strip, &area, &scene.usual) {
         solved.rects[part as usize] = Some(rect);
      }
   }
   solved.middle = rest;
   for piece in pieces.iter().filter(shown) {
      let part = piece.part;
      solved.rects[part as usize] = match (part, piece.place) {
         (ScreenPart::MessageBox, _) => continue,
         (_, ScreenPlace::Free(spot)) => Some(placed(spot, least(part), &window)),
         (ScreenPart::Chat, ScreenPlace::Docked(dock)) => {
            Some(inside(part, dock, &rest, &scene.usual))
         },
         (ScreenPart::Chat, ScreenPlace::Usual) => Some(rest),
         _ => continue,
      };
   }
   if let Some(panel) = solved.rect(ScreenPart::Panel) {
      for piece in pieces.iter().filter(shown) {
         if !matches!(piece.place, ScreenPlace::Free(_)) || piece.part == ScreenPart::Panel {
            continue;
         }
         if let Some(rect) = &mut solved.rects[piece.part as usize] {
            *rect = beside(*rect, panel, least(piece.part));
         }
      }
   }
   let usual_panel = pieces
      .iter()
      .filter(shown)
      .any(|piece| piece.part == ScreenPart::Panel && piece.place == ScreenPlace::Usual);
   if usual_panel {
      let panel = panel_at_home(&solved, scene, &window);
      solved.rects[ScreenPart::Panel as usize] = Some(panel);
      if let Some(channels) = &mut solved.rects[ScreenPart::Channels as usize]
         && channels.wide >= 2.0 * panel.wide
      {
         channels.left += panel.wide;
         channels.wide -= panel.wide;
      }
   }
   if let Some(chat) = scene.pane.or_else(|| solved.rect(ScreenPart::Chat))
      && let Some(piece) = pieces
         .iter()
         .filter(shown)
         .find(|piece| piece.part == ScreenPart::MessageBox)
   {
      solved.rects[ScreenPart::MessageBox as usize] = match piece.place {
         ScreenPlace::Usual => None,
         ScreenPlace::Docked(dock) => {
            Some(inside(ScreenPart::MessageBox, dock, &chat, &scene.usual))
         },
         ScreenPlace::Free(spot) => {
            Some(placed(spot, least(ScreenPart::MessageBox), &window).within(&chat))
         },
      };
   }
   solved
}

fn shrink(strips: &mut [Strip], flat: bool, whole: f32) {
   let chat = SMALLEST_CHAT[usize::from(flat)];
   let room = whole - chat;
   let along = |strip: &&mut Strip| sideways(strip.edge) == flat;
   let (mut sum, mut least) = (0.0, 0.0);
   for strip in strips.iter_mut().filter(along) {
      sum += strip.size;
      least += strip.least;
   }
   if sum <= room {
      return;
   }
   let share = if sum > least {
      ((room - least) / (sum - least)).clamp(0.0, 1.0)
   } else {
      0.0
   };
   for strip in strips.iter_mut().filter(along) {
      strip.size = ((strip.size - strip.least).mul_add(share, strip.least)).round();
   }
   let hard = (whole - chat / 2.0).max(whole / 2.0);
   if least > hard {
      for strip in strips.iter_mut().filter(along) {
         strip.size = (strip.size * hard / least).floor();
      }
   }
}

fn share(strip: &Strip, area: &Rect, usual: &Usual) -> Vec<(ScreenPart, Rect)> {
   let flat = sideways(strip.edge);
   let full = if flat { area.wide } else { area.tall };
   let mut lengths = strip
      .held
      .iter()
      .map(|(part, dock)| length_of(*part, *dock, flat, full, usual))
      .collect::<Vec<_>>();
   let sum = lengths.iter().sum::<f32>();
   if sum > full {
      for length in &mut lengths {
         *length = (*length * full / sum).floor();
      }
   }
   let long = |hold| {
      strip
         .held
         .iter()
         .zip(&lengths)
         .find(|((_, dock), _)| dock.hold == hold)
         .map_or(0.0, |(_, length)| *length)
   };
   let (start, end) = (long(Hold::Start), long(Hold::End));
   strip
      .held
      .iter()
      .zip(&lengths)
      .map(|((part, dock), &length)| {
         let at = match dock.hold {
            Hold::Fill | Hold::Start => 0.0,
            Hold::Center => {
               ((full - length) / 2.0)
                  .round()
                  .min(full - end - length)
                  .max(start)
            },
            Hold::End => full - length,
         };
         (*part, along(area, flat, at, length))
      })
      .collect()
}

fn length_of(part: ScreenPart, dock: Dock, flat: bool, full: f32, usual: &Usual) -> f32 {
   if dock.hold == Hold::Fill {
      return full;
   }
   let percent = finite(dock.length, 0.0);
   let length = if percent > 0.0 {
      full * percent.clamp(SHORTEST_LENGTH, WHOLE) / WHOLE
   } else if part == ScreenPart::Panel {
      usual.panel[usize::from(!flat)]
   } else {
      full * THIRD / WHOLE
   };
   length
      .round()
      .max(least(part)[usize::from(!flat)])
      .min(full)
}

const fn along(area: &Rect, flat: bool, at: f32, length: f32) -> Rect {
   if flat {
      Rect {
         left: area.left + at,
         wide: length,
         ..*area
      }
   } else {
      Rect {
         top: area.top + at,
         tall: length,
         ..*area
      }
   }
}

fn inside(part: ScreenPart, dock: Dock, around: &Rect, usual: &Usual) -> Rect {
   let across = usize::from(sideways(dock.edge));
   let asked = finite(dock.size, 0.0);
   let size = if asked > 0.0 {
      asked
   } else {
      usual_size(part, dock.edge, usual)
   };
   let most = [around.wide, around.tall][across];
   let mut rest = *around;
   let strip = rest.cut(dock.edge, size.max(least(part)[across]).min(most));
   let full = if across == 1 { strip.wide } else { strip.tall };
   let length = length_of(part, dock, across == 1, full, usual);
   let at = match dock.hold {
      Hold::Fill | Hold::Start => 0.0,
      Hold::Center => ((full - length) / 2.0).round(),
      Hold::End => full - length,
   };
   along(&strip, across == 1, at, length)
}

fn placed(spot: Spot, least: [f32; 2], window: &Rect) -> Rect {
   let part =
      |percent: f32, whole: f32| (finite(percent, 0.0).clamp(0.0, WHOLE) * whole / WHOLE).round();
   Rect {
      left: part(spot.across, window.wide),
      top:  part(spot.down, window.tall),
      wide: part(spot.wide, window.wide).max(least[0]),
      tall: part(spot.tall, window.tall).max(least[1]),
   }
   .within(window)
}

fn beside(rect: Rect, panel: Rect, least: [f32; 2]) -> Rect {
   let shared = rect.right().min(panel.right()) - rect.left.max(panel.left);
   let level = rect.top < panel.bottom() && panel.top < rect.bottom();
   if shared <= 0.0 || !level {
      return rect;
   }
   if shared >= rect.wide.min(panel.wide) / 2.0 {
      if rect.top < panel.top - 1.0 {
         return rect;
      }
      let top = panel.bottom();
      return Rect {
         top,
         tall: (rect.bottom() - top).max(least[1]),
         ..rect
      };
   }
   if rect.left >= panel.left {
      let left = panel.right();
      return Rect {
         left,
         wide: (rect.right() - left).max(least[0]),
         ..rect
      };
   }
   Rect {
      wide: (panel.left - rect.left).max(least[0]),
      ..rect
   }
}

fn panel_at_home(solved: &Solved, scene: &Scene, window: &Rect) -> Rect {
   let tall = scene.usual.panel[1];
   let servers = solved.rect(ScreenPart::Servers);
   let column = solved.rect(ScreenPart::Channels).map(|channels| {
      servers
         .filter(|servers| {
            (servers.right() == channels.left || channels.right() == servers.left)
               && servers.bottom() == channels.bottom()
               && servers.wide < servers.tall
         })
         .map_or(channels, |servers| {
            Rect {
               left: servers.left.min(channels.left),
               wide: servers.wide + channels.wide,
               ..channels
            }
         })
   });
   let around = column.unwrap_or(Rect {
      wide: scene.usual.panel[0],
      ..solved.middle
   });
   let usual = scene.usual.panel[0];
   let wide = if around.wide >= 2.0 * usual {
      usual
   } else {
      around.wide
   };
   Rect {
      left: around.left,
      top: if scene.panel_up {
         around.top + HEADER_HEIGHT
      } else {
         around.bottom() - tall
      },
      wide: wide.max(least(ScreenPart::Panel)[0]),
      tall,
   }
   .within(window)
}

#[derive(Clone, Copy)]
pub struct Look {
   pub place:    ScreenPlace,
   pub hidden:   bool,
   pub round:    Option<f32>,
   pub pictured: bool,
}

impl Look {
   fn moved(&self) -> bool {
      self.hidden || self.place != ScreenPlace::Usual
   }
}

pub struct Redraws {
   left:  u8,
   last:  Option<Instant>,
   until: Option<Instant>,
   pause: Duration,
}

impl Redraws {
   pub const fn new() -> Self {
      Self {
         left:  MOST_REDRAWS,
         last:  None,
         until: None,
         pause: FIRST_PAUSE,
      }
   }

   pub fn allow(&mut self, now: Instant) -> bool {
      if self.until.is_some_and(|until| now < until) {
         return false;
      }
      let quiet = self
         .last
         .map_or(Duration::MAX, |last| now.saturating_duration_since(last));
      if quiet > self.pause + CALM {
         *self = Self::new();
      } else if self.until.take().is_some() || quiet > CALM {
         self.left = MOST_REDRAWS;
      }
      if self.left == 0 {
         self.until = Some(now + self.pause);
         self.pause = (self.pause * 2).min(LONGEST_PAUSE);
         log::warn!("layout: the areas keep changing on their own, redrawing pauses");
         return false;
      }
      self.left -= 1;
      self.last = Some(now);
      true
   }
}

#[derive(Clone, Copy)]
struct Measured {
   window:  Option<Rect>,
   earlier: Option<Rect>,
   parts:   [Option<Rect>; PARTS],
   body:    Option<Rect>,
   bar:     Option<Rect>,
   starts:  [Option<[f32; 2]>; SLOTS],
   seen:    [u64; SLOTS],
   frame:   u64,
   main:    Option<(usize, Instant)>,
}

static PIECES: Mutex<Vec<ScreenPiece>> = Mutex::new(Vec::new());
static LOOKS: Mutex<[Option<Look>; PARTS]> = Mutex::new([None; PARTS]);
static USED: AtomicBool = AtomicBool::new(false);
static MOVED: AtomicBool = AtomicBool::new(false);
static PICTURED: AtomicBool = AtomicBool::new(false);
static BARRED: AtomicBool = AtomicBool::new(false);
static PLACED: AtomicBool = AtomicBool::new(false);
static REVISION: AtomicU64 = AtomicU64::new(1);
static FOLLOWED: AtomicU64 = AtomicU64::new(0);
static SOLVED: Mutex<Option<Solved>> = Mutex::new(None);
static SCENE: Mutex<Option<Scene>> = Mutex::new(None);
static RESIZING: AtomicBool = AtomicBool::new(false);
static QUIET_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);
static STOCK: Mutex<Option<Solved>> = Mutex::new(None);
static MEMBERS: AtomicBool = AtomicBool::new(false);
static REDRAWS: Mutex<Redraws> = Mutex::new(Redraws::new());
static MEASURED: Mutex<Measured> = Mutex::new(Measured {
   window:  None,
   earlier: None,
   parts:   [None; PARTS],
   body:    None,
   bar:     None,
   starts:  [None; SLOTS],
   seen:    [0; SLOTS],
   frame:   1,
   main:    None,
});

pub fn set(pieces: &[ScreenPiece]) -> bool {
   let mut held = PIECES.lock().unwrap_or_else(PoisonError::into_inner);
   if held.as_slice() == pieces {
      return true;
   }
   held.clear();
   held.extend_from_slice(pieces);
   let mut looks = [None; PARTS];
   for piece in pieces {
      looks[piece.part as usize].get_or_insert(Look {
         place:    piece.place,
         hidden:   piece.hidden,
         round:    piece.round,
         pictured: piece.picture.is_some(),
      });
   }
   *LOOKS.lock().unwrap_or_else(PoisonError::into_inner) = looks;
   MOVED.store(looks.iter().flatten().any(Look::moved), Ordering::Release);
   PICTURED.store(
      looks.iter().flatten().any(|look| look.pictured),
      Ordering::Release,
   );
   USED.store(!pieces.is_empty(), Ordering::Release);
   REVISION.fetch_add(1, Ordering::AcqRel);
   drop(held);
   fresh_input();
   crate::accessories::redraw_all_windows();
   true
}

fn fresh_input() {
   *REDRAWS.lock().unwrap_or_else(PoisonError::into_inner) = Redraws::new();
}

pub fn used() -> bool {
   USED.load(Ordering::Acquire)
      || crate::mana_theme::over_gradient()
         .is_some_and(|over| over.panel.is_some() || over.field.is_some())
}

pub fn pictured() -> bool {
   PICTURED.load(Ordering::Acquire)
}

pub fn active() -> bool {
   MOVED.load(Ordering::Acquire)
}

pub fn piece(part: ScreenPart) -> Option<Look> {
   if !used() {
      return None;
   }
   LOOKS.lock().unwrap_or_else(PoisonError::into_inner)[part as usize]
}

pub fn is_moved(part: ScreenPart) -> bool {
   piece(part).as_ref().is_some_and(Look::moved)
}

pub fn is_hidden(part: ScreenPart) -> bool {
   piece(part).is_some_and(|piece| piece.hidden)
}

pub fn is_free(part: ScreenPart) -> bool {
   piece(part).is_some_and(|piece| !piece.hidden && matches!(piece.place, ScreenPlace::Free(_)))
}

pub fn solved() -> Option<Solved> {
   if !PLACED.load(Ordering::Acquire) {
      return None;
   }
   *SOLVED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn follow(scene: &Scene) -> Option<Solved> {
   let revision = REVISION.load(Ordering::Acquire);
   let same = SCENE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .replace(*scene)
      == Some(*scene);
   if same && FOLLOWED.load(Ordering::Acquire) == revision {
      return solved();
   }
   let next = active().then(|| solve(&pieces(), scene));
   *STOCK.lock().unwrap_or_else(PoisonError::into_inner) =
      next.is_none().then(|| solve(&[], scene));
   FOLLOWED.store(revision, Ordering::Release);
   place(next);
   follow_pictures();
   next
}

pub fn follow_window(window: [f32; 2]) {
   if !active() {
      return;
   }
   let scene = *SCENE.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(scene) = scene.filter(|scene| scene.window != window) {
      follow(&Scene { window, ..scene });
   }
}

pub fn rest() -> bool {
   if FOLLOWED.swap(0, Ordering::AcqRel) == 0 {
      return false;
   }
   *STOCK.lock().unwrap_or_else(PoisonError::into_inner) = None;
   place(None);
   crate::picture::show_parts(Vec::new());
   true
}

fn place(next: Option<Solved>) {
   let before = std::mem::replace(
      &mut *SOLVED.lock().unwrap_or_else(PoisonError::into_inner),
      next,
   );
   PLACED.store(next.is_some(), Ordering::Release);
   crate::arrange::follow_bar(next.and_then(|solved| solved.rect(ScreenPart::Servers)));
   if !alike(before.as_ref(), next.as_ref(), Solved::like) && settle() {
      crate::server_list::refilter();
   }
}

fn follow_pictures() {
   if !pictured() {
      crate::picture::show_parts(Vec::new());
      return;
   }
   let cuts = pieces()
      .into_iter()
      .filter_map(|piece| {
         let picture = piece.picture?;
         let rect = rect_of(piece.part)?;
         Some(crate::picture::Cut {
            part: piece.part,
            picture,
            area: crate::picture::area(rect.wide, rect.tall),
            round: piece.round.is_some_and(|round| round > 0.0),
         })
      })
      .collect();
   crate::picture::show_parts(cuts);
}

pub fn set_resizing(now: bool) {
   RESIZING.store(now, Ordering::Release);
}

pub fn resizing() -> bool {
   RESIZING.load(Ordering::Acquire)
}

fn settle_after_resize() {
   static RUNNING: AtomicBool = AtomicBool::new(false);
   *QUIET_UNTIL.lock().unwrap_or_else(PoisonError::into_inner) =
      Some(Instant::now() + RESIZE_QUIET);
   if RUNNING.swap(true, Ordering::AcqRel) {
      return;
   }
   let started = std::thread::Builder::new()
      .name("velacord-layout".to_owned())
      .spawn(|| {
         loop {
            let until = QUIET_UNTIL
               .lock()
               .unwrap_or_else(PoisonError::into_inner)
               .unwrap_or_else(Instant::now);
            let now = Instant::now();
            if now >= until {
               break;
            }
            std::thread::sleep(until - now);
         }
         RUNNING.store(false, Ordering::Release);
         RESIZING.store(false, Ordering::Release);
         crate::accessories::redraw_all_windows();
      });
   if started.is_err() {
      RUNNING.store(false, Ordering::Release);
      crate::accessories::redraw_all_windows();
   }
}

fn settle() -> bool {
   static WAITING: AtomicBool = AtomicBool::new(false);
   if RESIZING.load(Ordering::Acquire) {
      settle_after_resize();
      return false;
   }
   if WAITING.swap(true, Ordering::AcqRel) {
      return true;
   }
   if !REDRAWS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .allow(Instant::now())
   {
      WAITING.store(false, Ordering::Release);
      return false;
   }
   let started = std::thread::Builder::new()
      .name("velacord-layout".to_owned())
      .spawn(|| {
         std::thread::sleep(SETTLE);
         WAITING.store(false, Ordering::Release);
         crate::accessories::redraw_all_windows();
      });
   if let Err(err) = started {
      WAITING.store(false, Ordering::Release);
      log::warn!("layout: {err}");
      crate::accessories::redraw_all_windows();
   }
   true
}

pub fn preview(pieces: &[ScreenPiece]) -> Option<Solved> {
   let scene = *SCENE.lock().unwrap_or_else(PoisonError::into_inner);
   scene.map(|scene| solve(pieces, &scene))
}

pub fn forget(part: ScreenPart) {
   MEASURED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .parts[part as usize] = None;
}

pub fn set_members(shown: bool) {
   if MEMBERS.swap(shown, Ordering::AcqRel) == shown {
      return;
   }
   if !shown {
      forget(ScreenPart::Members);
   }
   if used() {
      settle();
   }
}

pub fn members_shown() -> bool {
   MEMBERS.load(Ordering::Acquire)
}

pub fn pieces() -> Vec<ScreenPiece> {
   PIECES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone()
}

pub fn rect_of(part: ScreenPart) -> Option<Rect> {
   if is_hidden(part) {
      return None;
   }
   let stock = *STOCK.lock().unwrap_or_else(PoisonError::into_inner);
   solved()
      .or(stock)
      .and_then(|solved| solved.rect(part))
      .or_else(|| measured(part))
}

pub fn measured(part: ScreenPart) -> Option<Rect> {
   MEASURED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .parts[part as usize]
}

pub fn size_of_window() -> [f32; 2] {
   MEASURED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .window
      .map_or([0.0; 2], |window| [window.wide, window.tall])
}

pub fn watch_window(div: &mut BareBox) {
   watch(div, PARTS);
}

pub fn watch_body(div: &mut BareBox) {
   watch(div, PARTS + 1);
}

#[cfg(x86_desktop)]
pub fn watch_bar(div: &mut BareBox) {
   BARRED.store(true, Ordering::Release);
   watch(div, PARTS + 2);
}

#[cfg(x86_desktop)]
pub fn bar() -> Option<Rect> {
   MEASURED.lock().unwrap_or_else(PoisonError::into_inner).bar
}

pub fn body_origin() -> Option<[f32; 2]> {
   MEASURED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .body
      .map(|body| [body.left, body.top])
}

pub fn watch_part(div: &mut BareBox, part: ScreenPart) {
   watch(div, part as usize);
}

#[expect(clippy::cast_precision_loss, reason = "there are only a few parts")]
fn watch(div: &mut BareBox, slot: usize) {
   for (end, tall) in [(false, MARKER_START), (true, MARKER_END)] {
      let Some(mut marker) = bare_box() else {
         return;
      };
      dress_box(&mut marker, |style| {
         let inset = if end {
            gpui_px(0.0)
         } else {
            gpui::share_done(1.0)
         };
         style.set(style.at.position, ABSOLUTE);
         style.lengths(&[style.at.inset[1], style.at.inset[2]], inset);
         style.length(style.at.size[0], gpui_px(MARKER_PX + slot as f32));
         style.length(style.at.size[1], gpui_px(tall));
      });
      if !modal::on_mouse_press(&mut marker, ptr::dangling_mut(), &NOTHING) {
         return;
      }
      if let Some(mut marker) = gpui::box_as_any(marker) {
         append_any(div, &mut marker);
      }
   }
}

static NOTHING: ClosureTable = ClosureTable {
   drop_in_place: keep as *const std::ffi::c_void,
   size:          0,
   align:         1,
   run_once:      ignore as *const std::ffi::c_void,
   run_again:     ignore as *const std::ffi::c_void,
   call:          ignore as *const std::ffi::c_void,
   extra:         ptr::null(),
};

const unsafe extern "C" fn keep(_data: *mut u8) {}

const unsafe fn ignore(
   _data: *const u8,
   _event: *mut u8,
   _phase: u8,
   _hitbox: *const std::ffi::c_void,
   _window: *const std::ffi::c_void,
   _app: *mut u8,
) {
}

pub fn measure(window: usize, [left, top, wide, tall]: [f32; 4]) -> bool {
   if wide < MARKER_PX - 1.0 || !(used() || BARRED.load(Ordering::Acquire)) {
      return false;
   }
   let slot = (wide - MARKER_PX).round();
   if !(0.0..SLOTS as f32).contains(&slot) {
      return false;
   }
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "the range was just checked"
   )]
   let slot = slot as usize;
   let corner = [left + wide, top + tall];
   let mut measured = MEASURED.lock().unwrap_or_else(PoisonError::into_inner);
   if tall < f32::midpoint(MARKER_START, MARKER_END) {
      if slot == PARTS && !measured.enter(window, Instant::now()) {
         return true;
      }
      let frame = measured.frame;
      if measured.main.is_some_and(|(main, _)| main != window)
         || std::mem::replace(&mut measured.seen[slot], frame) == frame
      {
         return true;
      }
      measured.starts[slot] = Some(corner);
      return true;
   }
   let Some([left, top]) = measured.starts[slot].take() else {
      return true;
   };
   let rect = Rect {
      left,
      top,
      wide: corner[0] - left,
      tall: corner[1] - top,
   };
   let held = match slot {
      PARTS => &mut measured.window,
      slot if slot == PARTS + 1 => &mut measured.body,
      slot if slot > PARTS => &mut measured.bar,
      slot => &mut measured.parts[slot],
   };
   if held.is_some_and(|held| held.like(&rect)) {
      return true;
   }
   let before = held.replace(rect);
   let fresh = slot == PARTS && {
      let earlier = std::mem::replace(&mut measured.earlier, before);
      !earlier.is_some_and(|earlier| earlier.like(&rect))
   };
   drop(measured);
   if fresh {
      fresh_input();
   }
   settle();
   true
}

impl Measured {
   fn enter(&mut self, window: usize, now: Instant) -> bool {
      let other = self.main.is_some_and(|(main, at)| {
         main != window && now.saturating_duration_since(at) < SAME_WINDOW
      });
      if !other {
         self.main = Some((window, now));
         self.frame += 1;
      }
      !other
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const SCENE: Scene = Scene {
      window:   [1300.0, 900.0],
      usual:    Usual {
         servers:     72.0,
         servers_bar: 72.0,
         channels:    300.0,
         members:     264.0,
         panel:       [372.0, 98.0],
         title:       32.0,
         message:     66.0,
      },
      servers:  Edge::Left,
      channels: Edge::Left,
      panel_up: false,
      pane:     None,
      present:  [true; PARTS],
   };

   fn piece(part: ScreenPart, place: ScreenPlace) -> ScreenPiece {
      ScreenPiece {
         part,
         place,
         hidden: false,
         round: None,
         picture: None,
      }
   }

   fn dock(part: ScreenPart, edge: Edge, hold: Hold, size: f32, length: f32) -> ScreenPiece {
      piece(
         part,
         ScreenPlace::Docked(Dock {
            edge,
            hold,
            size,
            length,
         }),
      )
   }

   fn rect(left: f32, top: f32, wide: f32, tall: f32) -> Rect {
      Rect {
         left,
         top,
         wide,
         tall,
      }
   }

   #[test]
   fn a_taller_panel_pushes_free_parts_below_it() {
      let channels = ScreenPlace::Free(Spot {
         across: 0.0,
         down:   10.0,
         wide:   20.0,
         tall:   80.0,
      });
      let chat = ScreenPlace::Free(Spot {
         across: 20.0,
         down:   10.0,
         wide:   50.0,
         tall:   80.0,
      });
      let pieces = [
         dock(ScreenPart::Panel, Edge::Top, Hold::Start, 0.0, 20.0),
         piece(ScreenPart::Channels, channels),
         piece(ScreenPart::Chat, chat),
      ];
      let tall = Scene {
         usual: Usual {
            panel: [372.0, 199.0],
            ..SCENE.usual
         },
         ..SCENE
      };
      let solved = solve(&pieces, &tall);
      assert_eq!(
         solved.rect(ScreenPart::Panel),
         Some(rect(72.0, 32.0, 246.0, 199.0))
      );
      assert_eq!(
         solved.rect(ScreenPart::Channels),
         Some(rect(0.0, 231.0, 260.0, 579.0))
      );
      assert_eq!(
         solved.rect(ScreenPart::Chat),
         Some(rect(318.0, 90.0, 592.0, 720.0))
      );
      let short = solve(&pieces, &SCENE);
      assert_eq!(
         short.rect(ScreenPart::Channels),
         Some(rect(0.0, 130.0, 260.0, 680.0))
      );
   }

   #[test]
   fn nothing_set_is_stock() {
      let solved = solve(&[], &SCENE);
      assert_eq!(
         solved.rect(ScreenPart::TitleBar),
         Some(rect(0.0, 0.0, 1300.0, 32.0))
      );
      assert_eq!(
         solved.rect(ScreenPart::Servers),
         Some(rect(0.0, 32.0, 72.0, 868.0))
      );
      assert_eq!(
         solved.rect(ScreenPart::Channels),
         Some(rect(72.0, 32.0, 300.0, 868.0))
      );
      assert_eq!(
         solved.rect(ScreenPart::Panel),
         Some(rect(0.0, 802.0, 372.0, 98.0))
      );
      assert_eq!(solved.middle, rect(372.0, 32.0, 928.0, 868.0));
      assert_eq!(solved.rect(ScreenPart::Members), None);
   }

   #[test]
   fn one_moved_part_keeps_its_rank() {
      let solved = solve(
         &[dock(
            ScreenPart::Servers,
            Edge::Bottom,
            Hold::Fill,
            0.0,
            0.0,
         )],
         &SCENE,
      );
      assert_eq!(
         solved.rect(ScreenPart::Servers),
         Some(rect(0.0, 828.0, 1300.0, 72.0))
      );
      assert_eq!(
         solved.rect(ScreenPart::Panel),
         Some(rect(0.0, 730.0, 300.0, 98.0))
      );
   }

   #[test]
   fn the_first_piece_gets_the_corner() {
      let channels = dock(ScreenPart::Channels, Edge::Bottom, Hold::Fill, 200.0, 0.0);
      let members = dock(ScreenPart::Members, Edge::Right, Hold::Fill, 264.0, 0.0);
      let first = solve(&[channels.clone(), members.clone()], &SCENE);
      assert_eq!(
         first.rect(ScreenPart::Members).map(|rect| rect.bottom()),
         Some(700.0)
      );
      let second = solve(&[members, channels], &SCENE);
      assert_eq!(
         second.rect(ScreenPart::Members).map(|rect| rect.bottom()),
         Some(900.0)
      );
   }

   #[test]
   fn the_title_bar_keeps_the_whole_top() {
      let channels = dock(ScreenPart::Channels, Edge::Right, Hold::Fill, 0.0, 0.0);
      for pieces in [vec![channels.clone()], vec![
         channels.clone(),
         piece(ScreenPart::TitleBar, ScreenPlace::Usual),
      ]] {
         let solved = solve(&pieces, &SCENE);
         assert_eq!(
            solved.rect(ScreenPart::TitleBar),
            Some(rect(0.0, 0.0, 1300.0, 32.0))
         );
         assert_eq!(
            solved.rect(ScreenPart::Channels),
            Some(rect(1000.0, 32.0, 300.0, 868.0))
         );
      }
   }

   #[test]
   fn a_raised_panel_leaves_the_header_free() {
      let scene = Scene {
         panel_up: true,
         ..SCENE
      };
      let solved = solve(
         &[dock(
            ScreenPart::Channels,
            Edge::Right,
            Hold::Fill,
            0.0,
            0.0,
         )],
         &scene,
      );
      assert_eq!(
         solved.rect(ScreenPart::Panel),
         Some(rect(1000.0, 82.0, 300.0, 98.0))
      );
   }

   #[test]
   fn parts_that_are_not_listed_stay_inside_their_usual_neighbours() {
      let free = ScreenPlace::Free(Spot {
         across: 30.0,
         down:   20.0,
         wide:   45.0,
         tall:   60.0,
      });
      let pieces = [
         piece(ScreenPart::Chat, free),
         dock(ScreenPart::Servers, Edge::Left, Hold::Fill, 0.0, 0.0),
      ];
      let solved = solve(&pieces, &SCENE);
      assert_eq!(
         solved.rect(ScreenPart::Servers).map(|rect| rect.left),
         Some(0.0)
      );
      assert_eq!(
         solved.rect(ScreenPart::Channels).map(|rect| rect.left),
         Some(72.0)
      );
   }

   #[test]
   fn areas_that_never_settle_wait_longer_each_time() {
      const EACH_MS: u64 = 100;
      let start = Instant::now();
      let at = |ms: u64| start + Duration::from_millis(ms);
      let (mut redraws, mut bursts) = (Redraws::new(), Vec::<(u64, u8)>::new());
      let mut drew = false;
      for ms in (0..1_000_000).step_by(EACH_MS as usize) {
         let draws = redraws.allow(at(ms));
         match bursts.last_mut() {
            Some((_, length)) if drew && draws => *length += 1,
            _ if draws => bursts.push((ms, 1)),
            _ => {},
         }
         drew = draws;
      }
      assert!(bursts.iter().all(|&(_, length)| length == MOST_REDRAWS));
      let drawing = u64::from(MOST_REDRAWS) * EACH_MS;
      let pauses = bursts
         .windows(2)
         .map(|pair| (pair[1].0 - pair[0].0 - drawing) / 1000);
      assert_eq!(pauses.collect::<Vec<_>>(), [
         5, 10, 20, 40, 80, 160, 300, 300
      ]);

      let rested =
         |redraws: &mut Redraws, ms: u64| (0..99).all(|step| redraws.allow(at(ms + step * 3100)));
      assert!(rested(&mut redraws, 9_000_000));
   }

   #[test]
   fn a_second_window_enters_once_the_first_was_quiet_for_a_second() {
      let mut measured = *MEASURED.lock().unwrap_or_else(PoisonError::into_inner);
      measured.main = None;
      let start = Instant::now();
      for (window, ms, enters) in [
         (7, 0, true),
         (8, 400, false),
         (7, 900, true),
         (8, 1899, false),
         (8, 1900, true),
         (7, 2000, false),
      ] {
         let now = start + Duration::from_millis(ms);
         assert_eq!(measured.enter(window, now), enters, "{window} at {ms} ms");
      }
   }

   #[test]
   fn neighbours_share_one_strip() {
      let solved = solve(
         &[
            dock(ScreenPart::Servers, Edge::Bottom, Hold::Center, 72.0, 50.0),
            dock(ScreenPart::Panel, Edge::Bottom, Hold::Start, 98.0, 25.0),
            piece(ScreenPart::Channels, ScreenPlace::Usual),
         ],
         &SCENE,
      );
      assert_eq!(
         solved.rect(ScreenPart::Servers),
         Some(rect(325.0, 802.0, 650.0, 98.0))
      );
      assert_eq!(
         solved.rect(ScreenPart::Panel),
         Some(rect(0.0, 802.0, 325.0, 98.0))
      );
      assert_eq!(solved.middle.tall, 900.0 - 32.0 - 98.0);
   }

   #[test]
   fn free_parts_are_percent_take_no_room_and_stay_inside() {
      let free = piece(
         ScreenPart::Channels,
         ScreenPlace::Free(Spot {
            across: 90.0,
            down:   50.0,
            wide:   30.0,
            tall:   5.0,
         }),
      );
      let solved = solve(&[free], &SCENE);
      assert_eq!(
         solved.rect(ScreenPart::Channels),
         Some(rect(910.0, 450.0, 390.0, 120.0))
      );
      assert_eq!(solved.middle, rect(72.0, 32.0, 1228.0, 868.0));
   }

   #[test]
   fn hidden_and_missing_parts_take_no_room() {
      let mut members = dock(ScreenPart::Members, Edge::Left, Hold::Fill, 0.0, 0.0);
      assert_eq!(solve(&[members.clone()], &SCENE).middle.wide, 664.0);
      members.hidden = true;
      assert_eq!(solve(&[members.clone()], &SCENE).middle.wide, 928.0);
      members.hidden = false;
      let mut scene = SCENE;
      scene.present[ScreenPart::Members as usize] = false;
      assert_eq!(solve(&[members], &scene).middle.wide, 928.0);
   }

   #[test]
   fn a_small_window_keeps_room_for_the_chat() {
      let mut scene = SCENE;
      for window in [[940.0, 500.0], [600.0, 400.0], [200.0, 100.0], [
         f32::NAN,
         0.0,
      ]] {
         scene.window = window;
         let solved = solve(
            &[
               dock(ScreenPart::Members, Edge::Right, Hold::Fill, 900.0, 0.0),
               dock(ScreenPart::Channels, Edge::Bottom, Hold::Fill, 900.0, 0.0),
            ],
            &scene,
         );
         assert!(
            solved.middle.wide > 0.0 && solved.middle.tall > 0.0,
            "{window:?} {solved:?}"
         );
         for rect in solved
            .rects
            .into_iter()
            .flatten()
            .filter(|_| window[0] > 500.0)
         {
            assert!(
               rect.left >= 0.0 && rect.right() <= window[0],
               "{window:?} {rect:?}"
            );
            assert!(
               rect.top >= 0.0 && rect.bottom() <= window[1],
               "{window:?} {rect:?}"
            );
         }
      }
      scene.window = [940.0, 500.0];
      let solved = solve(
         &[dock(
            ScreenPart::Members,
            Edge::Right,
            Hold::Fill,
            900.0,
            0.0,
         )],
         &scene,
      );
      assert!(solved.middle.wide >= SMALLEST_CHAT[0] - 1.0);
   }

   #[test]
   fn the_message_box_stays_in_the_chat() {
      let solved = solve(
         &[dock(
            ScreenPart::MessageBox,
            Edge::Bottom,
            Hold::Center,
            0.0,
            50.0,
         )],
         &SCENE,
      );
      assert_eq!(
         solved.rect(ScreenPart::MessageBox),
         Some(rect(604.0, 834.0, 464.0, 66.0))
      );
   }
}
