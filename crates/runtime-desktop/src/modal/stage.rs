use std::{
   mem,
   sync::{
      Arc,
      Mutex,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
   thread,
   time::Instant,
};

use super::{
   choice::Choice,
   form::{
      Form,
      Status,
   },
   motion::{
      Motion,
      Place,
   },
   redraw::redraw_overlays,
   spec::{
      PageDialogSpec,
      WhenPressed,
   },
};
use crate::switches::{
   Flag,
   locked,
};

#[derive(Clone)]
pub struct Page {
   id:            u64,
   pub spec:      PageDialogSpec,
   runs_on_close: Option<WhenPressed>,
}

#[derive(Clone)]
pub enum Content {
   Page(Page),
   Choice(PageDialogSpec, Arc<Choice>),
   Form(Form),
}

struct Window {
   content: Content,
   below:   Option<Page>,
}

pub struct Frame {
   pub content:   Content,
   pub progress:  f32,
   pub is_open:   bool,
   pub is_moving: bool,
   pub number:    u64,
}

struct Stage {
   open:    Option<Window>,
   leaving: Option<Window>,
   motion:  Option<Motion>,
   number:  u64,
}

static STAGE: Mutex<Stage> = Mutex::new(Stage::empty());
static IS_VISIBLE: Flag = Flag::off();

impl Window {
   fn page(&self) -> Option<Page> {
      match &self.content {
         Content::Page(page) => Some(page.clone()),
         Content::Choice(..) | Content::Form(_) => self.below.clone(),
      }
   }

   fn unanswered(&self) -> Option<&Choice> {
      match &self.content {
         Content::Choice(_, choice) => Some(choice),
         Content::Page(_) | Content::Form(_) => None,
      }
   }

   const fn page_to_change(&mut self) -> Option<&mut Page> {
      match &mut self.content {
         Content::Page(page) => Some(page),
         Content::Choice(..) => self.below.as_mut(),
         Content::Form(_) => None,
      }
   }

   fn drawn(&mut self) -> Content {
      let content = self.content.clone();
      if let Content::Form(form) = &mut self.content {
         form.is_new = false;
      }
      content
   }
}

impl Stage {
   const fn empty() -> Self {
      Self {
         open:    None,
         leaving: None,
         motion:  None,
         number:  0,
      }
   }

   fn place(&self, now: Instant) -> Place {
      self.motion.map_or(Place::START, |motion| motion.place(now))
   }

   fn open(&mut self, window: Window, now: Instant) {
      match self.open.as_ref() {
         Some(before) => {
            if let Some(choice) = before.unanswered() {
               choice.close();
            }
         },
         None => self.motion = Some(Motion::opening(self.place(now), now)),
      }
      self.number = self.number.wrapping_add(1).max(1);
      self.leaving = None;
      self.open = Some(window);
   }

   fn page(&mut self, id: u64) -> Option<&mut Page> {
      let page = self.open.as_mut().and_then(Window::page_to_change)?;
      (page.id == id).then_some(page)
   }

   fn close_if(&mut self, is_meant: impl FnOnce(&Content) -> bool, now: Instant) -> bool {
      let is_open = self
         .open
         .as_ref()
         .is_some_and(|open| is_meant(&open.content));
      is_open && self.close(now)
   }

   fn close(&mut self, now: Instant) -> bool {
      let Some(mut window) = self.open.take() else {
         return false;
      };
      if let Some(choice) = window.unanswered() {
         choice.close();
      }
      if let Some(page) = window.below.take() {
         self.leaving = None;
         self.open = Some(Window {
            content: Content::Page(page),
            below:   None,
         });
      } else {
         self.motion = Some(Motion::closing(self.place(now), now));
         self.leaving = Some(window);
      }
      true
   }

   fn frame(&mut self, now: Instant) -> Option<Frame> {
      let place = self.motion.map(|motion| motion.place(now));
      if place.is_none_or(|place| place.is_there) {
         self.motion = None;
         self.leaving = None;
      }
      let is_open = self.open.is_some();
      let content = match (&mut self.open, &mut self.leaving) {
         (Some(open), _) => open.drawn(),
         (None, Some(leaving)) => {
            let mut content = leaving.content.clone();
            if let Content::Form(form) = &mut content {
               form.is_new = false;
            }
            content
         },
         (None, None) => return None,
      };
      Some(Frame {
         content,
         progress: place.map_or(1.0, |place| place.at),
         is_open,
         is_moving: self.motion.is_some(),
         number: self.number,
      })
   }
}

fn change<T>(change: impl FnOnce(&mut Stage) -> T) -> T {
   let mut stage = locked(&STAGE);
   let result = change(&mut stage);
   IS_VISIBLE.turn(stage.open.is_some() || stage.leaving.is_some());
   result
}

fn change_shown(change_it: impl FnOnce(&mut Stage) -> bool) -> bool {
   let is_changed = change(change_it);
   if is_changed {
      redraw_overlays();
   }
   is_changed
}

pub fn is_visible() -> bool {
   IS_VISIBLE.is_on()
}

pub fn is_moving() -> bool {
   locked(&STAGE).motion.is_some()
}

pub fn open_number() -> Option<u64> {
   let stage = locked(&STAGE);
   stage.open.is_some().then_some(stage.number)
}

pub fn opened() -> Option<Content> {
   let stage = locked(&STAGE);
   stage.open.as_ref().map(|window| window.content.clone())
}

pub fn frame() -> Option<Frame> {
   change(|stage| stage.frame(Instant::now()))
}

fn show(content: Content, below: impl FnOnce(&Window) -> Option<Page>) {
   change_shown(|stage| {
      let below = stage.open.as_ref().and_then(below);
      stage.open(Window { content, below }, Instant::now());
      true
   });
}

pub fn show_alone(content: Content) {
   show(content, |_| None);
}

pub fn show_over_page(content: Content) {
   show(content, Window::page);
}

pub fn show_over_open_page(content: Content) {
   show(content, |open| {
      match &open.content {
         Content::Page(page) => Some(page.clone()),
         Content::Choice(..) | Content::Form(_) => None,
      }
   });
}

pub fn close_if(is_meant: impl FnOnce(&Content) -> bool) -> bool {
   change_shown(|stage| stage.close_if(is_meant, Instant::now()))
}

pub fn close_open() {
   let runs_on_close = {
      let mut stage = locked(&STAGE);
      match stage.open.as_mut().map(|open| &mut open.content) {
         Some(Content::Page(page)) => page.runs_on_close.take(),
         _ => None,
      }
   };
   if let Some(runs_on_close) = runs_on_close {
      thread::spawn(move || runs_on_close());
   }
   close_if(|_| true);
}

pub fn show_status(status: Status) {
   change_shown(|stage| {
      let open = stage.open.as_mut().map(|open| &mut open.content);
      if let Some(Content::Form(form)) = open {
         form.status = status;
      }
      true
   });
}

pub fn open_page(spec: PageDialogSpec) -> u64 {
   open_page_instead_of(spec, None)
}

pub fn open_page_instead_of(spec: PageDialogSpec, runs_on_close: Option<WhenPressed>) -> u64 {
   static NEXT: AtomicU64 = AtomicU64::new(1);
   let id = NEXT.fetch_add(1, Ordering::Relaxed);
   show_alone(Content::Page(Page {
      id,
      spec,
      runs_on_close,
   }));
   id
}

pub fn swap_page(id: u64, spec: PageDialogSpec) -> bool {
   change_shown(|stage| {
      let Some(page) = stage.page(id) else {
         return false;
      };
      drop(mem::replace(&mut page.spec, spec));
      true
   })
}

pub fn take_page_down(id: u64) {
   close_if(|content| matches!(content, Content::Page(page) if page.id == id));
}

#[cfg(test)]
mod tests {
   use std::time::Duration;

   use super::*;

   fn spec(title: &str) -> PageDialogSpec {
      PageDialogSpec {
         title:    title.to_owned(),
         sections: Vec::new(),
      }
   }

   fn page(title: &str) -> Page {
      Page {
         id:            1,
         spec:          spec(title),
         runs_on_close: None,
      }
   }

   fn alone(content: Content) -> Window {
      Window {
         content,
         below: None,
      }
   }

   fn title(frame: &Frame) -> &str {
      match &frame.content {
         Content::Page(page) => &page.spec.title,
         Content::Choice(spec, _) => &spec.title,
         Content::Form(_) => "form",
      }
   }

   #[test]
   fn every_new_window_starts_fresh() {
      let now = Instant::now();
      let mut stage = Stage::empty();
      stage.open(alone(Content::Page(page("one"))), now);
      let first = stage.frame(now).expect("a window").number;
      assert_eq!(stage.frame(now).expect("a window").number, first);
      stage.open(alone(Content::Page(page("two"))), now);
      let second = stage.frame(now).expect("a window").number;
      assert_ne!(first, second);
      stage.close(now);
      stage.open(alone(Content::Page(page("three"))), now);
      assert_ne!(second, stage.frame(now).expect("a window").number);
   }

   #[test]
   fn a_window_moves_in_and_is_gone_after_it_moved_out() {
      let now = Instant::now();
      let soon = now + Duration::from_millis(40);
      let late = now + Duration::from_secs(2);
      let mut stage = Stage::empty();
      assert!(stage.frame(now).is_none());
      stage.open(alone(Content::Page(page("one"))), now);
      let frame = stage.frame(soon).expect("a window");
      assert!(frame.is_open && frame.progress > 0.0 && stage.motion.is_some());
      assert!(stage.close(soon));
      let frame = stage.frame(soon).expect("still moving out");
      assert!(!frame.is_open);
      assert_eq!(title(&frame), "one");
      assert!(stage.frame(late).is_none());
      assert!(stage.leaving.is_none() && stage.motion.is_none());
      assert!(!stage.close(late));
   }

   #[test]
   fn an_open_window_rests() {
      let now = Instant::now();
      let late = now + Duration::from_secs(2);
      let mut stage = Stage::empty();
      stage.open(alone(Content::Page(page("one"))), now);
      let frame = stage.frame(late).expect("a window");
      assert_eq!((frame.progress, stage.motion.is_none()), (1.0, true));
   }

   #[test]
   fn the_page_below_comes_back() {
      let now = Instant::now();
      let mut stage = Stage::empty();
      let choice = Arc::new(Choice::default());
      stage.open(
         Window {
            content: Content::Choice(spec("really?"), Arc::clone(&choice)),
            below:   Some(page("below")),
         },
         now,
      );
      assert_eq!(title(&stage.frame(now).expect("a window")), "really?");
      assert_eq!(choice.wait(Duration::ZERO), None);
      assert!(stage.close(now));
      assert_eq!(choice.wait(Duration::ZERO), Some(-1));
      let frame = stage.frame(now).expect("a window");
      assert_eq!((title(&frame), frame.is_open), ("below", true));
   }

   #[test]
   fn a_choice_that_is_covered_is_answered() {
      let now = Instant::now();
      let mut stage = Stage::empty();
      let choice = Arc::new(Choice::default());
      stage.open(alone(Content::Choice(spec("?"), Arc::clone(&choice))), now);
      stage.open(alone(Content::Page(page("one"))), now);
      assert_eq!(choice.wait(Duration::ZERO), Some(-1));
   }

   #[test]
   fn only_the_meant_page_is_changed_or_closed() {
      let now = Instant::now();
      let soon = now + Duration::from_millis(40);
      let mut stage = Stage::empty();
      assert!(stage.page(1).is_none());
      stage.open(alone(Content::Page(page("one"))), now);
      assert!(stage.page(2).is_none());
      assert!(stage.page(1).is_some());
      let is_form = |content: &Content| matches!(content, Content::Form(_));
      assert!(!stage.close_if(is_form, soon));
      assert!(stage.frame(soon).expect("a window").is_open);
      assert!(stage.close_if(|content| !is_form(content), soon));
      assert!(!stage.frame(soon).expect("still moving out").is_open);
      assert!(!stage.close_if(|_| true, soon));
   }
}
