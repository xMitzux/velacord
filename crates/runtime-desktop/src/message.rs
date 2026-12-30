use std::sync::OnceLock;

use phoenix_sigs::locate::message::{
   JsonOfMessage,
   json_of_message,
};

use crate::{
   detour::{
      X86_STUB,
      function_at,
      guarded,
   },
   located::{
      self,
      LazyMap,
   },
};

mod value;
pub mod writer;

use value::{
   Entry,
   Root,
   Value,
};

static FOUND: OnceLock<JsonOfMessage> = OnceLock::new();
static ENTRY: OnceLock<Entry> = OnceLock::new();

pub fn install(ix: &LazyMap<'_>) {
   match located::get("message::json_of_message", || json_of_message(ix)) {
      Ok(found) => {
         log::info!("message json: to_value @ {:#x}", found.read);
         FOUND.get_or_init(|| found);
      },
      Err(err) => {
         log::info!("message json: {err}, trying the JSON writer");
         writer::install(ix);
      },
   }
}

pub unsafe fn json(message: *const u8, id: u64) -> Option<String> {
   type Read = unsafe extern "C" fn(*mut Root, *const u8);
   type Free = unsafe extern "C" fn(*mut Root);

   let Some(found) = FOUND.get().filter(|_| X86_STUB) else {
      return unsafe { writer::json(message, id) };
   };
   let read: Read = function_at(found.read);
   let free: Free = function_at(found.free);
   let mut root = Root::empty();
   unsafe { read(&raw mut root, message) };
   let value = root.value()?;
   let json = guarded(|| unsafe { read_message(value, id) });
   unsafe { free(&raw mut root) };
   json.flatten()
}

unsafe fn read_message(message: Value, id: u64) -> Option<String> {
   let id = id.to_string();
   let entry = if let Some(entry) = ENTRY.get() {
      entry
   } else {
      let fits = |entry: &Entry| message.starts_with_id(entry, &id);
      let entry = Entry::KNOWN.into_iter().find(fits)?;
      ENTRY.get_or_init(|| entry)
   };
   if !message.starts_with_id(entry, &id) {
      return None;
   }
   unsafe { message.json(entry) }
}
