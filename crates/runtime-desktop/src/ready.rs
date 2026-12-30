use std::{
   cell::Cell,
   slice,
   str,
   sync::atomic::{
      AtomicPtr,
      AtomicUsize,
      Ordering,
   },
   thread,
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_runtime::gateway;
use phoenix_sigs::locate::ready;

use crate::{
   detour::Original,
   discord::memory::{
      self,
      VecParts,
   },
   located::{
      self,
      LazyMap,
   },
   same_text,
   switches::ForNow,
   threads,
};

type ReadyCall = unsafe extern "C" fn(*mut u8, usize, usize, usize) -> *mut u8;
type TextCall = unsafe fn(*const u8) -> (*const u8, usize);
type CopyCall = fn(&[u8]) -> Option<VecParts>;
type ParseCall = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;

const READY: &str = "READY";
const REST: &str = "READY_SUPPLEMENTAL";
const LONGEST_READY: usize = 2 << 20;
const LONGEST_REST: usize = 64 << 20;
const IN_USE: Duration = Duration::from_secs(60);

static ON_READY: Original<ReadyCall> = Original::new();
static TEXT: Original<TextCall> = Original::new();
static PARSE_REST: Original<ParseCall> = Original::new();

thread_local! {
   static HANDLING: Cell<bool> = const { Cell::new(false) };
}

#[repr(C)]
struct SharedText {
   owners: [AtomicUsize; 2],
   room:   AtomicUsize,
   start:  AtomicPtr<u8>,
   len:    AtomicUsize,
   from:   usize,
   to:     AtomicUsize,
}

impl SharedText {
   fn change(&self, event: &[u8], json: &str, copy: CopyCall) -> Result<OldText, &'static str> {
      let whole = VecParts {
         cap: self.room.load(Ordering::Acquire),
         ptr: self.start.load(Ordering::Acquire),
         len: self.len.load(Ordering::Acquire),
      };
      let (from, to) = (self.from, self.to.load(Ordering::Acquire));
      let here = (whole.ptr.addr().wrapping_add(from), to.wrapping_sub(from));
      if here != (event.as_ptr().addr(), event.len()) || to > whole.len || whole.len > whole.cap {
         return Err("its text is stored another way");
      }
      let bytes = unsafe { whole.read() };
      let mut text = [&bytes[..from], json.as_bytes(), &bytes[to..]].concat();
      text.resize(text.len().max(bytes.len()), b' ');
      let new = copy(&text).ok_or("there is no memory for its new text")?;
      self.start.store(new.ptr, Ordering::Release);
      self.len.store(new.len, Ordering::Release);
      self.to.store(from + json.len(), Ordering::Release);
      self.room.store(new.cap, Ordering::Release);
      Ok(OldText(whole))
   }
}

struct OldText(VecParts);

unsafe impl Send for OldText {}

impl OldText {
   fn free(self) {
      unsafe { memory::free(self.0.ptr, self.0.cap, 1) };
   }

   fn free_later(self) {
      let freed = threads::spawn("velacord-old-ready", move || {
         thread::sleep(IN_USE);
         self.free();
      });
      if let Err(err) = freed {
         log::warn!("ready: the old text stays in memory: {err}");
      }
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("ready::source_of_ready", || {
      let handler = gateway::handler_before(READY).ok_or("READY isn't handled anywhere")?;
      ready::source(ix, handler)
   });
   match found {
      Ok(found) => unsafe {
         if TEXT.at_entry(image, found.text, frame_text, "ready")
            && ON_READY.at_builder(image, found.handler, on_ready, "ready")
         {
            log::info!(
               "ready: following it at {:#x}, its text at {:#x}",
               found.handler,
               found.text
            );
         }
      },
      Err(err) => log::warn!("ready: {err}, nobody can change READY"),
   }
}

pub fn supplemental(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("ready::parses_supplement", || {
      let handler = gateway::handler_before(REST).ok_or("nothing handles READY_SUPPLEMENTAL")?;
      ready::parses_supplement(ix, handler)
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

fn ask_plugins(text: &[u8]) -> Option<String> {
   let event = gateway::event(READY).filter(|&event| gateway::listened(event))?;
   if text.len() > LONGEST_READY {
      let size = text.len() / 1024;
      log::warn!("ready: {size} KB of READY go through untouched");
      return None;
   }
   let original = str::from_utf8(text).ok()?;
   let json = gateway::intercept(event, original)?;
   Some(same_text::with_changes(original, &json).unwrap_or(json))
}

unsafe extern "C" fn on_ready(out: *mut u8, this: usize, cx: usize, rest: usize) -> *mut u8 {
   let _handling = ForNow::set(&HANDLING, true);
   unsafe { ON_READY.function()(out, this, cx, rest) }
}

unsafe fn frame_text(frame: *const u8) -> (*const u8, usize) {
   let read = TEXT.function();
   let (start, len) = unsafe { read(frame) };
   if start.is_null() || !HANDLING.replace(false) {
      return (start, len);
   }
   let text = unsafe { slice::from_raw_parts(start, len) };
   let Some(json) = ask_plugins(text) else {
      return (start, len);
   };
   let shared = unsafe { &**frame.cast::<*const SharedText>() };
   match shared.change(text, &json, VecParts::copy) {
      Ok(old) => {
         old.free_later();
         log::info!("ready: READY was changed ({} KB)", len / 1024);
      },
      Err(why) => log::warn!("ready: READY stays as it is, {why}"),
   }
   unsafe { read(frame) }
}

unsafe extern "C" fn parse_rest(out: *mut u8, start: *const u8, len: usize) -> *mut u8 {
   let parse = PARSE_REST.function();
   let parsed = unsafe { parse(out, start, len) };
   if !start.is_null()
      && let Some(event) = gateway::event(REST)
   {
      if len > LONGEST_REST {
         log::warn!("ready: {REST} of {} KB go by without a look", len / 1024);
      } else if let Ok(json) = str::from_utf8(unsafe { slice::from_raw_parts(start, len) }) {
         gateway::observe(event, json);
      }
   }
   parsed
}

#[cfg(test)]
mod tests {
   use std::mem;

   use super::*;

   const FRAME: &str = r#"{"t":"READY","d":{"v":9},"s":1}"#;

   fn parts(text: &'static str) -> VecParts {
      VecParts {
         cap: text.len(),
         ptr: text.as_ptr().cast_mut(),
         len: text.len(),
      }
   }

   fn shared() -> (SharedText, &'static [u8]) {
      let (from, to) = (17, 24);
      let VecParts { cap, ptr, len } = parts(FRAME);
      let text = SharedText {
         owners: [3, 1].map(AtomicUsize::new),
         room: cap.into(),
         start: ptr.into(),
         len: len.into(),
         from,
         to: to.into(),
      };
      (text, &FRAME.as_bytes()[from..to])
   }

   fn copy(bytes: &[u8]) -> Option<VecParts> {
      let text = String::from_utf8(bytes.to_vec()).ok()?;
      Some(parts(text.leak()))
   }

   fn read(text: SharedText) -> (&'static str, &'static str) {
      let (start, len) = (text.start.into_inner(), text.len.into_inner());
      assert_eq!(text.owners.map(AtomicUsize::into_inner), [3, 1]);
      assert_eq!(text.room.into_inner(), len);
      let whole = str::from_utf8(unsafe { slice::from_raw_parts(start, len) }).unwrap();
      (whole, &whole[text.from..text.to.into_inner()])
   }

   #[test]
   fn only_the_event_in_the_frame_changes() {
      let (text, event) = shared();
      let json = r#"{"v":9,"a":[]}"#;
      let OldText(old) = text.change(event, json, copy).unwrap();
      assert_eq!(
         (old.ptr.cast_const(), old.len),
         (FRAME.as_ptr(), FRAME.len())
      );
      assert_eq!(
         read(text),
         (r#"{"t":"READY","d":{"v":9,"a":[]},"s":1}"#, json)
      );
   }

   #[test]
   fn a_shorter_event_never_shortens_the_frame() {
      let (text, event) = shared();
      assert!(text.change(event, "{}", copy).is_ok());
      assert_eq!(read(text), (r#"{"t":"READY","d":{},"s":1}     "#, "{}"));
   }

   #[test]
   fn a_frame_stored_another_way_stays() {
      let (mut text, event) = shared();
      let elsewhere = event.to_vec();
      assert!(text.change(&elsewhere, "{}", copy).is_err());
      assert!(text.change(&event[..6], "{}", copy).is_err());
      assert!(text.change(event, "{}", |_| None).is_err());
      let room = mem::replace(text.room.get_mut(), 3);
      assert!(text.change(event, "{}", copy).is_err());
      *text.room.get_mut() = room;
      assert_eq!(read(text), (FRAME, r#"{"v":9}"#));
   }

   #[test]
   fn the_text_is_laid_out_like_discords() {
      assert_eq!(mem::offset_of!(SharedText, start), 0x18);
      assert_eq!(mem::offset_of!(SharedText, from), 0x28);
      assert_eq!(size_of::<SharedText>(), 0x38);
   }
}
