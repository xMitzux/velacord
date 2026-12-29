use std::{
   sync::{
      Arc,
      Condvar,
      Mutex,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use crate::{
   modal,
   switches::{
      Flag,
      locked,
   },
};

mod banner;

pub use banner::build;

pub const DURATION: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct Notice {
   pub actions:   Vec<NoticeButton>,
   pub picture:   Option<Picture>,
   pub accent:    Option<u32>,
   pub title:     String,
   pub body:      Option<String>,
   pub source:    String,
   pub stays_for: Option<Duration>,
}

#[derive(Clone)]
pub struct Picture {
   pub url:   String,
   pub round: bool,
}

#[derive(Clone)]
pub struct NoticeButton {
   pub label:   String,
   pub primary: bool,
   pub run:     Arc<dyn Fn() + Send + Sync>,
}

impl Notice {
   pub fn plain(source: &str, title: &str, body: Option<&str>) -> Self {
      Self {
         source:    source.into(),
         title:     title.into(),
         body:      body.map(Into::into),
         accent:    None,
         stays_for: Some(DURATION),
         picture:   None,
         actions:   Vec::new(),
      }
   }
}

impl NoticeButton {
   pub fn new(label: &str, primary: bool, run: impl Fn() + Send + Sync + 'static) -> Self {
      let run = Arc::new(run);
      Self {
         label: label.into(),
         primary,
         run,
      }
   }
}

#[derive(Clone)]
struct Held {
   id:     u64,
   notice: Arc<Notice>,
   until:  Option<Instant>,
}

impl Held {
   fn time_left(&self, now: Instant) -> Option<f32> {
      let left = self.until?.saturating_duration_since(now);
      let whole = self.notice.stays_for?.as_secs_f32().max(f32::EPSILON);
      Some((left.as_secs_f32() / whole).min(1.0))
   }
}

struct Board {
   held: Vec<Held>,
   last: u64,
}

impl Board {
   const MOST: usize = 50;
   const AT_ONCE: usize = 3;

   const fn empty() -> Self {
      Self {
         held: Vec::new(),
         last: 0,
      }
   }

   const fn waiting(&self) -> usize {
      self.held.len().saturating_sub(Self::AT_ONCE)
   }

   fn add(&mut self, notice: Notice) -> u64 {
      self.last += 1;
      if self.held.len() == Self::MOST {
         self.held.remove(0);
      }
      self.held.push(Held {
         id:     self.last,
         notice: Arc::new(notice),
         until:  None,
      });
      self.last
   }

   fn remove(&mut self, id: u64) -> Option<Held> {
      let at = self.held.iter().position(|held| held.id == id)?;
      Some(self.held.remove(at))
   }

   fn show(&mut self, now: Instant) -> (Vec<Held>, bool) {
      let waiting = self.waiting();
      let shown = &mut self.held[waiting..];
      let mut has_started = false;
      for held in shown.iter_mut().filter(|held| held.until.is_none()) {
         held.until = held.notice.stays_for.and_then(|time| now.checked_add(time));
         has_started |= held.until.is_some();
      }
      (shown.to_vec(), has_started)
   }

   fn end(&mut self, now: Instant) -> bool {
      let before = self.held.len();
      self
         .held
         .retain(|held| held.until.is_none_or(|until| now < until));
      self.held.len() < before
   }

   fn next_end(&self) -> Option<Instant> {
      self.held.iter().filter_map(|held| held.until).min()
   }

   fn runs_down(&self) -> bool {
      let mut shown = self.held[self.waiting()..].iter();
      shown.any(|held| held.until.is_some())
   }
}

static BOARD: Mutex<Board> = Mutex::new(Board::empty());
static STARTED: Condvar = Condvar::new();
static READY: Flag = Flag::off();

pub fn enable(has_frames: bool) {
   if !READY.turn(true) {
      return;
   }
   thread::spawn(move || keep_time(has_frames));
   phoenix_ui_desktop::show_in_app(|title, body| {
      let notice = Notice::plain("Velacord", title, body);
      show(notice).is_some()
   });
}

pub fn show(notice: Notice) -> Option<u64> {
   if !READY.is_on() {
      return None;
   }
   let id = locked(&BOARD).add(notice);
   modal::refresh_overlays();
   Some(id)
}

pub fn show_when_ready(notice: Notice, wait: Duration) -> Option<u64> {
   const PAUSE: Duration = Duration::from_millis(250);

   let start = Instant::now();
   while !READY.is_on() && start.elapsed() < wait {
      thread::sleep(PAUSE);
   }
   show(notice)
}

fn dismiss(id: u64) -> Option<Held> {
   let held = locked(&BOARD).remove(id);
   modal::refresh_overlays();
   held
}

fn press(id: u64, action: usize) {
   let run = dismiss(id).and_then(|held| {
      let action = held.notice.actions.get(action)?;
      Some(Arc::clone(&action.run))
   });
   if let Some(run) = run {
      thread::spawn(move || run());
   }
}

fn keep_time(has_frames: bool) {
   const STEP: Duration = Duration::from_millis(250);
   const LONGEST: Duration = Duration::from_hours(1);

   let mut step = None;
   loop {
      let mut board = locked(&BOARD);
      let now = Instant::now();
      let has_ended = board.end(now);
      let runs = !has_frames && board.runs_down();
      step = runs.then(|| step.unwrap_or(now + STEP));
      if has_ended || step.is_some_and(|step| step <= now) {
         step = None;
         drop(board);
         modal::refresh_overlays();
         continue;
      }
      let next = board.next_end().into_iter().chain(step).min();
      let pause = next.map_or(LONGEST, |next| next - now);
      drop(STARTED.wait_timeout(board, pause));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn timed(seconds: u64) -> Notice {
      Notice {
         stays_for: Some(Duration::from_secs(seconds)),
         ..Notice::plain("test", "title", None)
      }
   }

   #[test]
   fn the_newest_three_are_shown_and_only_their_time_runs() {
      let mut board = Board::empty();
      let now = Instant::now();
      let ids = [4, 3, 2, 1].map(|seconds| board.add(timed(seconds)));
      assert_eq!(board.waiting(), 1);
      assert!(!board.runs_down());
      let (shown, has_started) = board.show(now);
      assert_eq!(
         shown.iter().map(|held| held.id).collect::<Vec<_>>(),
         ids[1..]
      );
      assert!(has_started && board.runs_down());
      assert!(!board.show(now).1);
      assert_eq!(board.next_end(), Some(now + Duration::from_secs(1)));
      assert!(!board.end(now + Duration::from_millis(999)));
      assert!(board.end(now + Duration::from_secs(1)));
      let (shown, has_started) = board.show(now + Duration::from_secs(1));
      assert_eq!(
         shown.iter().map(|held| held.id).collect::<Vec<_>>(),
         ids[..3]
      );
      assert!(has_started);
   }

   #[test]
   fn a_notice_without_an_end_stays() {
      let mut board = Board::empty();
      let id = board.add(Notice {
         stays_for: None,
         ..timed(1)
      });
      let now = Instant::now();
      let (shown, has_started) = board.show(now);
      assert!(!has_started && !board.runs_down());
      assert_eq!(shown[0].time_left(now), None);
      assert!(!board.end(now + Duration::from_hours(24)));
      assert!(board.remove(id).is_some());
      assert!(board.remove(id).is_none());
   }

   #[test]
   fn the_oldest_goes_when_the_board_is_full() {
      let mut board = Board::empty();
      let first = board.add(timed(1));
      for _ in 0..Board::MOST {
         board.add(timed(1));
      }
      assert_eq!(board.held.len(), Board::MOST);
      assert!(board.remove(first).is_none());
      assert!(board.remove(first + 1).is_some());
   }

   #[test]
   fn the_bar_shrinks_from_full_to_nothing() {
      let mut board = Board::empty();
      board.add(timed(4));
      let now = Instant::now();
      let (shown, _) = board.show(now);
      let left = |seconds| shown[0].time_left(now + Duration::from_secs(seconds));
      assert_eq!([0, 1, 4, 9].map(left), [
         Some(1.0),
         Some(0.75),
         Some(0.0),
         Some(0.0)
      ]);
      let later = now + Duration::from_secs(10);
      let (_, has_started) = board.show(later);
      assert!(!has_started);
      board.add(timed(4));
      let (shown, _) = board.show(later);
      assert_eq!(shown[1].time_left(now), Some(1.0));
   }
}
