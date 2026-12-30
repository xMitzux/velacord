use std::{
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_sigs::locate::message::{
   WriterToMessage,
   writer_to_message,
};

use crate::{
   detour::function_at,
   host::{
      Parts,
      peek,
      words_at,
   },
   located::{
      self,
      LazyMap,
   },
};

static FOUND: OnceLock<WriterToMessage> = OnceLock::new();

pub fn install(ix: &LazyMap<'_>) {
   match located::get("message::writer_to_message", || writer_to_message(ix)) {
      Ok(found) => {
         log::info!("the JSON of a message: {found:x?}");
         FOUND.get_or_init(|| found);
      },
      Err(err) => log::warn!("message json: {err}, actions on messages use the cache"),
   }
}

pub unsafe fn json(message: *const u8, id: u64) -> Option<String> {
   unsafe { written(FOUND.get()?, message, id) }
}

unsafe fn written(found: &WriterToMessage, message: *const u8, id: u64) -> Option<String> {
   type Write = unsafe extern "C" fn(*const u8, *mut *mut Parts) -> *mut c_void;
   type Free = unsafe extern "C" fn(*mut u8, usize, usize);

   let [held] = peek(message.addr().checked_add(found.id)?)?;
   if held as u64 != id {
      return None;
   }
   let write: Write = function_at(found.write);
   let free: Free = function_at(found.free);
   let mut out = Parts::empty(1);
   let mut writer = &raw mut out;
   let failed = unsafe { write(message, &raw mut writer) };
   let is_whole = failed.is_null() && out.len <= out.cap;
   let json = is_whole.then(|| unsafe { words_at(out.start(), out.len) });
   let json = json.flatten().map(str::to_owned);
   if out.cap > 0 {
      unsafe { free(out.start(), out.cap, 1) };
   }
   json.filter(|json| json.starts_with(&format!("{{\"id\":\"{id}\"")))
}

#[cfg(test)]
mod tests {
   use std::ptr;

   use super::*;
   use crate::detour::address_of;

   type Write = unsafe extern "C" fn(*const u8, *mut *mut Parts) -> *mut c_void;
   type Free = unsafe extern "C" fn(*mut u8, usize, usize);

   unsafe fn put(out: *mut *mut Parts, text: &str) {
      let text = text.to_owned().into_bytes().leak();
      let parts = Parts {
         cap: text.len(),
         ptr: text.as_mut_ptr().expose_provenance(),
         len: text.len(),
      };
      unsafe { (*out).write(parts) };
   }

   unsafe extern "C" fn good(_: *const u8, out: *mut *mut Parts) -> *mut c_void {
      unsafe { put(out, "{\"id\":\"7\",\"content\":\"\"}") };
      ptr::null_mut()
   }

   unsafe extern "C" fn other(_: *const u8, out: *mut *mut Parts) -> *mut c_void {
      unsafe { put(out, "{\"id\":\"8\"}") };
      ptr::null_mut()
   }

   unsafe extern "C" fn failing(_: *const u8, out: *mut *mut Parts) -> *mut c_void {
      unsafe { put(out, "{\"id\":\"7\"}") };
      ptr::without_provenance_mut(1)
   }

   unsafe extern "C" fn broken(_: *const u8, out: *mut *mut Parts) -> *mut c_void {
      const TEXT: &str = "{\"id\":\"7\"}";

      let parts = Parts {
         cap: 0,
         ptr: TEXT.as_ptr().expose_provenance(),
         len: TEXT.len(),
      };
      unsafe { (*out).write(parts) };
      ptr::null_mut()
   }

   unsafe extern "C" fn free(start: *mut u8, len: usize, _: usize) {
      drop(unsafe { Vec::from_raw_parts(start, len, len) });
   }

   #[test]
   fn only_the_asked_message_is_taken() {
      let message = [1_u64, 7];
      let json = |write: Write, id| {
         let found = WriterToMessage {
            write: address_of(write),
            free:  address_of(free as Free),
            id:    8,
         };
         unsafe { written(&found, message.as_ptr().cast(), id) }
      };
      assert_eq!(
         json(good, 7).as_deref(),
         Some("{\"id\":\"7\",\"content\":\"\"}")
      );
      assert_eq!(json(good, 8), None);
      assert_eq!(json(other, 7), None);
      assert_eq!(json(failing, 7), None);
      assert_eq!(json(broken, 7), None);
   }
}
