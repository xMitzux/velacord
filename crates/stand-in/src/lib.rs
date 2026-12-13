use std::{
   collections::VecDeque,
   ffi::c_void,
   hint::black_box,
   slice,
   str,
   sync::Mutex,
};

use phoenix_sigs::{
   HandlerResult,
   REST_WORDS,
};
use serde::Deserialize;
use serde_json::value::RawValue;

#[repr(C)]
#[derive(Clone, Copy)]
struct Str {
   ptr: *const u8,
   len: usize,
}

impl Str {
   const fn new(text: &'static str) -> Self {
      Self {
         ptr: text.as_ptr(),
         len: text.len(),
      }
   }

   const fn borrowed(text: &str) -> Self {
      Self {
         ptr: text.as_ptr(),
         len: text.len(),
      }
   }

   unsafe fn as_str<'a>(self) -> Option<&'a str> {
      str::from_utf8(unsafe { slice::from_raw_parts(self.ptr, self.len) }).ok()
   }
}

#[repr(C)]
struct Event {
   name: Str,
   data: Str,
   rest: [u64; REST_WORDS],
}

const OK: HandlerResult = HandlerResult::ok(usize::MAX - 1);

const fn bad_payload() -> HandlerResult {
   let mut result = OK;
   result.0[0] = 0;
   result.0[1] = 1;
   result
}

type Handler = extern "C" fn(*mut Store, *const Event, *mut c_void) -> HandlerResult;

#[repr(C)]
struct Entry {
   name:    Str,
   handler: Handler,
}

struct Registry([Entry; 4]);

unsafe impl Sync for Registry {}

static REGISTRY: Registry = Registry([
   Entry {
      name:    Str::new("MESSAGE_CREATE"),
      handler: message_create,
   },
   Entry {
      name:    Str::new("MESSAGE_UPDATE"),
      handler: message_update,
   },
   Entry {
      name:    Str::new("MESSAGE_DELETE"),
      handler: message_delete,
   },
   Entry {
      name:    Str::new("MESSAGE_DELETE_BULK"),
      handler: message_delete,
   },
]);

#[derive(Deserialize)]
struct Author {
   username: String,
}

#[derive(Deserialize)]
struct Message {
   id:         String,
   channel_id: String,
   content:    String,
   author:     Author,
}

#[derive(Deserialize)]
struct Deleted {
   id: String,
}

struct Store {
   messages: Vec<Message>,
}

static STORE: Mutex<Store> = Mutex::new(Store {
   messages: Vec::new(),
});

unsafe fn payload<'a, T: Deserialize<'a>>(event: *const Event) -> Option<T> {
   let data = unsafe { (*event).data.as_str()? };
   serde_json::from_str(data).ok()
}

extern "C" fn message_create(
   store: *mut Store,
   event: *const Event,
   _ctx: *mut c_void,
) -> HandlerResult {
   let Some(message) = (unsafe { payload::<Message>(event) }) else {
      return bad_payload();
   };
   println!(
      "[stand-in] #{} <{}> {}",
      message.channel_id, message.author.username, message.content
   );
   unsafe { &mut *store }.messages.push(message);
   OK
}

extern "C" fn message_update(
   store: *mut Store,
   event: *const Event,
   _ctx: *mut c_void,
) -> HandlerResult {
   let Some(update) = (unsafe { payload::<Message>(event) }) else {
      return bad_payload();
   };
   let store = unsafe { &mut *store };
   if let Some(message) = store
      .messages
      .iter_mut()
      .find(|message| message.id == update.id)
   {
      println!("[stand-in] edited {}: {}", update.id, update.content);
      *message = update;
   }
   OK
}

extern "C" fn message_delete(
   store: *mut Store,
   event: *const Event,
   _ctx: *mut c_void,
) -> HandlerResult {
   let Some(deleted) = (unsafe { payload::<Deleted>(event) }) else {
      return bad_payload();
   };
   unsafe { &mut *store }
      .messages
      .retain(|message| message.id != deleted.id);
   println!("[stand-in] deleted {}", deleted.id);
   OK
}

static TAKEN: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

extern "C" fn accept(_store: *mut Store, event: *const Event, _ctx: *mut c_void) -> HandlerResult {
   let Some(data) = (unsafe { (*event).data.as_str() }).filter(|data| !data.is_empty()) else {
      return bad_payload();
   };
   TAKEN
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .push_back(data.to_owned());
   OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn stand_in_gateway_taken(out: *mut u8, cap: usize) -> usize {
   let taken = TAKEN
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .pop_front()
      .unwrap_or_default();
   if taken.len() > cap {
      return 0;
   }
   unsafe { out.copy_from_nonoverlapping(taken.as_ptr(), taken.len()) };
   taken.len()
}

static EVENTS: Mutex<&'static [Entry]> = Mutex::new(&[]);

unsafe impl Send for Entry {}
unsafe impl Sync for Entry {}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn stand_in_gateway_events(names: *const u8, len: usize) -> *const c_void {
   let bytes = unsafe { slice::from_raw_parts(names, len) };
   let entries = String::from_utf8_lossy(bytes)
      .lines()
      .filter(|name| !name.is_empty())
      .map(|name| {
         Entry {
            name:    Str::new(name.to_owned().leak()),
            handler: black_box(accept),
         }
      })
      .collect::<Vec<Entry>>()
      .leak();
   *EVENTS
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner) = entries;
   entries.as_ptr().cast()
}

#[derive(Deserialize)]
struct Frame<'a> {
   t: &'a str,
   #[serde(borrow)]
   d: &'a RawValue,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn stand_in_gateway_receive(frame: *const u8, len: usize) -> bool {
   let bytes = unsafe { slice::from_raw_parts(frame, len) };
   let Ok(frame) = serde_json::from_slice::<Frame<'_>>(bytes) else {
      return false;
   };

   let registry = black_box(&REGISTRY);
   let added = *EVENTS
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
   let entries = if added.is_empty() {
      &registry.0[..]
   } else {
      added
   };
   let Some(entry) = entries.iter().find(|entry| {
      (unsafe { entry.name.as_str() }) == Some(frame.t)
   }) else {
      return false;
   };

   let event = Event {
      name: Str::borrowed(frame.t),
      data: Str::borrowed(frame.d.get()),
      rest: [0; REST_WORDS],
   };
   let mut store = STORE
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
   let result = (entry.handler)(&raw mut *store, &raw const event, std::ptr::null_mut());
   drop(store);
   result.is(OK.0[0])
}
