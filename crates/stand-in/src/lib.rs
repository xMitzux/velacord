use std::{
   collections::VecDeque,
   ffi::c_void,
   ptr,
   slice,
   str,
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
   },
};

use phoenix_sigs::{
   GatewayEvent,
   GatewayHandler,
   HandlerResult,
   REST_WORDS,
   RawStr,
};
use serde::Deserialize;
use serde_json::value::RawValue;

const ACCEPTED: usize = usize::MAX - 1;

#[repr(C)]
struct Record {
   name:    RawStr,
   handler: GatewayHandler,
}

struct Gateway {
   table: &'static [Record],
   taken: VecDeque<String>,
}

unsafe impl Send for Gateway {}

static GATEWAY: Mutex<Gateway> = Mutex::new(Gateway {
   table: &[],
   taken: VecDeque::new(),
});

fn gateway() -> MutexGuard<'static, Gateway> {
   GATEWAY.lock().unwrap_or_else(PoisonError::into_inner)
}

const fn raw(text: &str) -> RawStr {
   RawStr {
      ptr: text.as_ptr(),
      len: text.len(),
   }
}

const unsafe fn bytes<'a>(text: RawStr) -> &'a [u8] {
   unsafe { slice::from_raw_parts(text.ptr, text.len) }
}

extern "C" fn accept(
   _store: *mut c_void,
   event: *const GatewayEvent,
   _ctx: *mut c_void,
) -> HandlerResult {
   match str::from_utf8(unsafe { bytes((*event).data) }) {
      Ok(data) if !data.is_empty() => {
         gateway().taken.push_back(data.to_owned());
         HandlerResult::ok(ACCEPTED)
      },
      _ => refuse(),
   }
}

#[cold]
#[inline(never)]
extern "C" fn refuse() -> HandlerResult {
   let mut answer = HandlerResult::ok(0);
   answer.0[1] = 1;
   answer
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn stand_in_gateway_events(names: *const u8, len: usize) -> *const c_void {
   let names = String::from_utf8_lossy(unsafe { slice::from_raw_parts(names, len) }).into_owned();
   let table: Vec<Record> = String::leak(names)
      .lines()
      .filter(|name| !name.is_empty())
      .map(|name| {
         Record {
            name:    raw(name),
            handler: accept,
         }
      })
      .collect();
   let table: &'static [Record] = table.leak();
   gateway().table = table;
   table.as_ptr().cast()
}

#[derive(Deserialize)]
struct Frame<'a> {
   #[serde(rename = "t")]
   name: &'a str,
   #[serde(rename = "d", borrow)]
   data: &'a RawValue,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn stand_in_gateway_receive(frame: *const u8, len: usize) -> bool {
   let Ok(frame) =
      serde_json::from_slice::<Frame<'_>>(unsafe { slice::from_raw_parts(frame, len) })
   else {
      return false;
   };
   let table = gateway().table;
   let Some(record) = table
      .iter()
      .find(|record| unsafe { bytes(record.name) } == frame.name.as_bytes())
   else {
      return false;
   };
   let event = GatewayEvent {
      name: raw(frame.name),
      data: raw(frame.data.get()),
      rest: [0; REST_WORDS],
   };
   let answer = unsafe {
      let handler = (&raw const record.handler).read_volatile();
      let store = (&raw const GATEWAY).cast_mut().cast();
      handler(store, &raw const event, ptr::null_mut())
   };
   answer.is(ACCEPTED)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn stand_in_gateway_taken(out: *mut u8, room: usize) -> usize {
   match gateway().taken.pop_front() {
      Some(data) if data.len() <= room => {
         unsafe { out.copy_from_nonoverlapping(data.as_ptr(), data.len()) };
         data.len()
      },
      _ => 0,
   }
}
