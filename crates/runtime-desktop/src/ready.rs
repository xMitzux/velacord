use std::{
   cell::Cell,
   collections::VecDeque,
   slice,
   str,
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::gateway;
use phoenix_sigs::locate::ready;

use crate::{
   detour::Original,
   located::{
      self,
      LazyIndex,
   },
};

type ReadyFn = unsafe extern "C" fn(*mut u8, usize, usize, usize) -> *mut u8;
type TextFn = unsafe fn(*const u8) -> (*const u8, usize);
type ParseFn = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;

const READY: &str = "READY";
const REST: &str = "READY_SUPPLEMENTAL";
const LONGEST_READY: usize = 2 << 20;
const LONGEST_REST: usize = 64 << 20;

static ON_READY: Original<ReadyFn> = Original::new();
static TEXT: Original<TextFn> = Original::new();
static PARSE_REST: Original<ParseFn> = Original::new();
static FRAMES: Mutex<Frames> = Mutex::new(Frames::new());

thread_local! {
   static HANDLING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, PartialEq, Eq)]
struct Frame {
   address: usize,
   len:     usize,
   head:    Vec<u8>,
   tail:    Vec<u8>,
}

impl Frame {
   fn of(text: &[u8]) -> Self {
      const EDGE: usize = 64;
      let edge = text.len().min(EDGE);
      Self {
         address: text.as_ptr().addr(),
         len:     text.len(),
         head:    text[..edge].to_vec(),
         tail:    text[text.len() - edge..].to_vec(),
      }
   }
}

struct Frames {
   last:    Option<Frame>,
   changed: VecDeque<(Frame, String)>,
}

impl Frames {
   const KEPT: usize = 2;

   const fn new() -> Self {
      Self {
         last:    None,
         changed: VecDeque::new(),
      }
   }

   fn is_new(&mut self, frame: &Frame) -> bool {
      let new = self.last.as_ref() != Some(frame);
      if new {
         self.last = Some(frame.clone());
      }
      new
   }

   fn replacement(&self, text: &[u8]) -> Option<*const [u8]> {
      let same_place =
         |frame: &Frame| (frame.address, frame.len) == (text.as_ptr().addr(), text.len());
      let (_, json) = self
         .changed
         .iter()
         .rev()
         .find(|(frame, _)| same_place(frame) && *frame == Frame::of(text))?;
      Some(json.as_bytes())
   }

   fn keep(&mut self, frame: Frame, json: String) -> *const [u8] {
      let text: *const [u8] = json.as_bytes();
      self.changed.push_back((frame, json));
      while self.changed.len() > Self::KEPT {
         self.changed.pop_front();
      }
      text
   }
}

fn frames() -> MutexGuard<'static, Frames> {
   FRAMES.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = located::get("ready::ready_source", || {
      let handler = gateway::original_handler(READY).ok_or("no READY handler")?;
      ready::source(ix, handler)
   });
   match found {
      Ok(found) => unsafe {
         if TEXT.at_entry(image, found.text, frame_text, "ready")
            && ON_READY.at_builder(image, found.handler, on_ready, "ready")
         {
            log::info!(
               "ready: hooked the handler @ {:#x} and its text @ {:#x}",
               found.handler,
               found.text
            );
         }
      },
      Err(err) => log::warn!("ready: {err}, READY hooks stay off"),
   }
}

pub fn supplemental(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = located::get("ready::supplemental_parse", || {
      let handler = gateway::original_handler(REST).ok_or("no READY_SUPPLEMENTAL handler")?;
      ready::supplemental_parse(ix, handler)
   });
   match found {
      Ok(parse) => {
         if unsafe { PARSE_REST.at_builder(image, parse, parse_rest, "ready_supplemental") } {
            log::info!("ready: hooked the {REST} decode @ {parse:#x}");
         }
      },
      Err(err) => log::warn!("ready: {err}, {REST} stays unseen at startup"),
   }
}

fn ask_plugins(text: &[u8]) -> Option<*const [u8]> {
   let event = gateway::event(READY).filter(|&event| gateway::listened(event))?;
   let frame = Frame::of(text);
   if !frames().is_new(&frame) {
      return None;
   }
   let size = text.len() / 1024;
   if text.len() > LONGEST_READY {
      log::warn!("ready: READY of {size} KB passes unhooked");
      return None;
   }
   let json = gateway::intercept(event, str::from_utf8(text).ok()?)?;
   log::info!("ready: READY rewritten ({size} KB)");
   Some(frames().keep(frame, json))
}

unsafe extern "C" fn on_ready(out: *mut u8, this: usize, cx: usize, rest: usize) -> *mut u8 {
   let handle = ON_READY.function();
   let before = HANDLING.replace(true);
   let handled = unsafe { handle(out, this, cx, rest) };
   HANDLING.set(before);
   handled
}

unsafe fn frame_text(frame: *const u8) -> (*const u8, usize) {
   let read = TEXT.function();
   let (start, len) = unsafe { read(frame) };
   if start.is_null() {
      return (start, len);
   }
   let text = unsafe { slice::from_raw_parts(start, len) };
   let known = frames().replacement(text);
   let other = known.or_else(|| {
      if HANDLING.get() {
         ask_plugins(text)
      } else {
         None
      }
   });
   other.map_or((start, len), |other| (other.cast(), other.len()))
}

unsafe extern "C" fn parse_rest(out: *mut u8, start: *const u8, len: usize) -> *mut u8 {
   let parse = PARSE_REST.function();
   let parsed = unsafe { parse(out, start, len) };
   if !start.is_null()
      && let Some(event) = gateway::event(REST)
   {
      if len > LONGEST_REST {
         log::warn!("ready: {REST} of {} KB passes unseen", len / 1024);
      } else if let Ok(json) = str::from_utf8(unsafe { slice::from_raw_parts(start, len) }) {
         gateway::observe(event, json);
      }
   }
   parsed
}

#[cfg(test)]
mod tests {
   use super::*;

   fn text(kept: Option<*const [u8]>) -> Option<String> {
      kept.map(|kept| String::from_utf8_lossy(unsafe { &*kept }).into_owned())
   }

   #[test]
   fn a_changed_frame_is_found_again_until_its_text_differs() {
      let mut frames = Frames::new();
      let mut long = vec![b'a'; 500];
      let kept = frames.keep(Frame::of(&long), "{}".to_owned());
      assert_eq!(text(Some(kept)).as_deref(), Some("{}"));
      assert_eq!(text(frames.replacement(&long)).as_deref(), Some("{}"));
      assert!(frames.replacement(&long[..499]).is_none());
      long[499] = b'b';
      assert!(frames.replacement(&long).is_none());
   }

   #[test]
   fn the_newest_two_changed_frames_are_kept() {
      let mut frames = Frames::new();
      let texts = [b"one".to_vec(), b"two".to_vec(), b"six".to_vec()];
      for (number, frame) in texts.iter().enumerate() {
         frames.keep(Frame::of(frame), number.to_string());
      }
      let found = texts
         .each_ref()
         .map(|frame| text(frames.replacement(frame)));
      assert_eq!(found, [None, Some("1".to_owned()), Some("2".to_owned())]);
   }

   #[test]
   fn the_same_frame_is_new_only_once() {
      let mut frames = Frames::new();
      let (first, second) = (b"one".to_vec(), b"two".to_vec());
      assert!(frames.is_new(&Frame::of(&first)));
      assert!(!frames.is_new(&Frame::of(&first)));
      assert!(frames.is_new(&Frame::of(&second)));
   }
}
