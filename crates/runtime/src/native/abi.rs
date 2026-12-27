use std::{
   borrow::Cow,
   ffi::c_void,
   ptr,
   slice,
};

use super::{
   drawing::{
      self,
      Behind,
   },
   libraries,
   places,
};

pub const ABI_VERSION: u32 = 1;

pub type Reply = unsafe extern "C" fn(slot: *mut c_void, bytes: *const u8, len: usize);
pub type DrawCallback = unsafe extern "C" fn(renderer: usize, entering: i32);
pub type Call = unsafe extern "C" fn(arg: *const u8, len: usize, reply: Reply, slot: *mut c_void);

type Status = i32;
type Ask = unsafe extern "C" fn(
   context: usize,
   what: *const u8,
   len: usize,
   reply: Reply,
   slot: *mut c_void,
) -> Status;

const DONE: Status = 0;
const MISSING: Status = 1;
const REFUSED: Status = -1;

#[repr(C)]
pub struct Api {
   pub version:       u32,
   pub context:       usize,
   pub log:           unsafe extern "C" fn(context: usize, level: u32, text: *const u8, len: usize),
   pub hook: unsafe extern "C" fn(
      context: usize,
      target: *mut c_void,
      detour: *mut c_void,
      original: *mut *mut c_void,
   ) -> Status,
   pub unhook:        unsafe extern "C" fn(context: usize, target: *mut c_void) -> Status,
   pub query:         Ask,
   pub observe_draw: unsafe extern "C" fn(context: usize, callback: Option<DrawCallback>) -> Status,
   pub redraw:        unsafe extern "C" fn(context: usize),
   pub index:         unsafe extern "C" fn(context: usize) -> *const c_void,
   pub cached:        Ask,
   pub cache: unsafe extern "C" fn(
      context: usize,
      name: *const u8,
      len: usize,
      value: *const u8,
      value_len: usize,
   ) -> Status,
   pub keep_frames:   unsafe extern "C" fn(context: usize, on: i32) -> Status,
   pub present_again: unsafe extern "C" fn(context: usize, pace_with_display: i32),
   pub backdrop:
      unsafe extern "C" fn(context: usize, drawing: i32, reason: *const u8, len: usize) -> Status,
}

impl Api {
   pub(super) const fn of(library: usize) -> Self {
      Self {
         version: ABI_VERSION,
         context: library,
         log,
         hook,
         unhook,
         query,
         observe_draw,
         redraw,
         index,
         cached,
         cache,
         keep_frames,
         present_again,
         backdrop,
      }
   }
}

const fn status(done: bool) -> Status {
   if done { DONE } else { REFUSED }
}

unsafe fn bytes<'a>(at: *const u8, len: usize) -> Option<&'a [u8]> {
   if at.is_null() {
      return None;
   }
   Some(unsafe { slice::from_raw_parts(at, len) })
}

unsafe fn text<'a>(at: *const u8, len: usize) -> Option<Cow<'a, str>> {
   unsafe { bytes(at, len) }.map(String::from_utf8_lossy)
}

unsafe extern "C" fn log(context: usize, level: u32, message: *const u8, len: usize) {
   let Some(message) = (unsafe { text(message, len) }) else {
      return;
   };
   let level = match level {
      0 => log::Level::Error,
      1 => log::Level::Warn,
      2 => log::Level::Info,
      _ => log::Level::Debug,
   };
   log::log!(level, "[{}] {message}", libraries::owner(context));
}

unsafe extern "C" fn hook(
   context: usize,
   target: *mut c_void,
   detour: *mut c_void,
   original: *mut *mut c_void,
) -> Status {
   status(unsafe { libraries::hook(context, target, detour, original) })
}

unsafe extern "C" fn unhook(context: usize, target: *mut c_void) -> Status {
   status(libraries::unhook(context, target.addr()))
}

unsafe extern "C" fn query(
   context: usize,
   what: *const u8,
   len: usize,
   reply: Reply,
   slot: *mut c_void,
) -> Status {
   let answer = unsafe { text(what, len) }.and_then(|what| {
      match &*what {
         "home" => super::home().map(|home| home.to_string_lossy().into_owned()),
         "backdrop" => drawing::will_say(context).then(|| "1".to_owned()),
         what => crate::platform()?.native_query(what),
      }
   });
   unsafe { hand_over(answer.as_deref(), REFUSED, reply, slot) }
}

unsafe fn hand_over(
   answer: Option<&str>,
   otherwise: Status,
   reply: Reply,
   slot: *mut c_void,
) -> Status {
   let Some(answer) = answer else {
      return otherwise;
   };
   unsafe { reply(slot, answer.as_ptr(), answer.len()) };
   DONE
}

unsafe extern "C" fn observe_draw(context: usize, callback: Option<DrawCallback>) -> Status {
   status(drawing::observe(context, callback))
}

unsafe extern "C" fn redraw(_: usize) {
   if let Some(platform) = crate::platform() {
      platform.request_frames();
   }
}

unsafe extern "C" fn index(_: usize) -> *const c_void {
   ptr::with_exposed_provenance(places::index())
}

unsafe extern "C" fn cached(
   context: usize,
   name: *const u8,
   len: usize,
   reply: Reply,
   slot: *mut c_void,
) -> Status {
   let name = unsafe { text(name, len) };
   let Some((library, name)) = libraries::placed(context).zip(name) else {
      return REFUSED;
   };
   let found = places::find(&library, &name);
   unsafe { hand_over(found.as_deref(), MISSING, reply, slot) }
}

unsafe extern "C" fn cache(
   context: usize,
   name: *const u8,
   len: usize,
   value: *const u8,
   value_len: usize,
) -> Status {
   let kept = || {
      let name = unsafe { text(name, len) }?;
      let value = unsafe { bytes(value, value_len) }?;
      let value = serde_json::from_slice(value).ok()?;
      Some(places::keep(&libraries::placed(context)?, &name, value))
   };
   status(kept() == Some(true))
}

unsafe extern "C" fn keep_frames(context: usize, on: i32) -> Status {
   status(drawing::animate(context, on != 0))
}

unsafe extern "C" fn present_again(_: usize, pace_with_display: i32) {
   if let Some(platform) = crate::platform() {
      platform.present_again(pace_with_display != 0);
   }
}

unsafe extern "C" fn backdrop(
   context: usize,
   drawing: i32,
   reason: *const u8,
   len: usize,
) -> Status {
   let behind = if drawing == 0 {
      Behind::Stopped(unsafe { text(reason, len) }.map(Cow::into_owned))
   } else {
      Behind::Drawing
   };
   status(drawing::say(context, behind))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_library_that_is_gone_gets_nothing_done() {
      unsafe extern "C" fn never(_: *mut c_void, _: *const u8, _: usize) {
         panic!("there is nothing to answer");
      }

      let api = Api::of(usize::MAX);
      let (name, slot) = (b"name", ptr::null_mut());
      unsafe {
         assert_eq!(
            (api.query)(api.context, b"backdrop".as_ptr(), 8, never, slot),
            REFUSED
         );
         assert_eq!(
            (api.query)(api.context, ptr::null(), 8, never, slot),
            REFUSED
         );
         assert_eq!(
            (api.cached)(api.context, name.as_ptr(), 4, never, slot),
            REFUSED
         );
         assert_eq!(
            (api.cache)(api.context, name.as_ptr(), 4, b"1".as_ptr(), 1),
            REFUSED
         );
         assert_eq!((api.observe_draw)(api.context, None), REFUSED);
         assert_eq!((api.keep_frames)(api.context, 0), REFUSED);
         assert_eq!((api.backdrop)(api.context, 1, ptr::null(), 0), REFUSED);
         assert_eq!((api.unhook)(api.context, slot), REFUSED);
         assert_eq!(
            (api.hook)(api.context, slot, slot, ptr::null_mut()),
            REFUSED
         );
         (api.log)(api.context, 9, ptr::null(), 0);
      }
   }
}
