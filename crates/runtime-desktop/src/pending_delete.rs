use std::{
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::pending;

type RecordFn = unsafe extern "Rust" fn(*mut c_void, u64, u64, *mut u64) -> (u64, u64);
type RemoveFn = unsafe extern "C" fn(*mut c_void, u64, u64);
type NotifyFn = unsafe extern "C" fn(*mut c_void, *mut Event);

const EVENT_WORDS: usize = 0x40;

#[repr(C, align(16))]
struct Event([u64; EVENT_WORDS]);

static RECORD: OnceLock<RecordFn> = OnceLock::new();
static REMOVE: OnceLock<RemoveFn> = OnceLock::new();
static ANNOUNCED: OnceLock<RemoveFn> = OnceLock::new();
static NOTIFY: OnceLock<(NotifyFn, u64)> = OnceLock::new();

const DELETE: u64 = u64::MAX;

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("pending::pending_delete", || pending::pending_delete(ix))
   {
      Ok(found) => found,
      Err(err) => {
         log::warn!("pending delete: {err}, your own deleted messages leave the screen");
         return;
      },
   };
   let record = unsafe {
      crate::hook::<RecordFn>(
         image,
         found.record,
         record_detour as *const () as usize,
         "pending delete record hook failed",
      )
   };
   let remove = found.remove.and_then(|remove| unsafe {
      crate::hook::<RemoveFn>(
         image,
         remove,
         remove_detour as *const () as usize,
         "pending delete removal hook failed",
      )
   });
   if let Some(copy) = found.announced {
      let notify = unsafe { std::mem::transmute::<usize, NotifyFn>(copy.notify) };
      let _ = NOTIFY.set((notify, copy.event));
      let announced = unsafe {
         crate::hook::<RemoveFn>(
            image,
            copy.remove,
            announced_detour as *const () as usize,
            "pending delete announced removal hook failed",
         )
      };
      if let Some(announced) = announced {
         let _ = ANNOUNCED.set(announced);
      }
   }
   if let Some(record) = record {
      let _ = RECORD.set(record);
   }
   if let Some(remove) = remove {
      let _ = REMOVE.set(remove);
   }
   log::info!(
      "pending delete: hooked record @ {:#x} ({}), removal @ {:x?} ({}), announced ({})",
      found.record,
      RECORD.get().is_some(),
      found.remove,
      REMOVE.get().is_some(),
      ANNOUNCED.get().is_some()
   );
}

fn kept(channel: u64, message: u64) -> bool {
   channel != 0
      && message != 0
      && std::panic::catch_unwind(|| {
         phoenix_runtime::gateway::check_optimistic_delete(channel, message)
      })
      .unwrap_or(false)
}

unsafe extern "Rust" fn record_detour(
   store: *mut c_void,
   channel: u64,
   message: u64,
   action: *mut u64,
) -> (u64, u64) {
   let orig = *RECORD
      .get()
      .expect("the detour only runs once RECORD is set");
   let delete = !action.is_null() && unsafe { action.read_unaligned() } == DELETE;
   if delete && kept(channel, message) {
      return (0, 0);
   }
   unsafe { orig(store, channel, message, action) }
}

unsafe extern "C" fn remove_detour(store: *mut c_void, channel: u64, message: u64) {
   let orig = *REMOVE
      .get()
      .expect("the detour only runs once REMOVE is set");
   if kept(channel, message) {
      return;
   }
   unsafe { orig(store, channel, message) }
}

unsafe extern "C" fn announced_detour(store: *mut c_void, channel: u64, message: u64) {
   let orig = *ANNOUNCED
      .get()
      .expect("the detour only runs once ANNOUNCED is set");
   if kept(channel, message)
      && let Some(&(notify, tag)) = NOTIFY.get()
   {
      let mut event = Event([0; EVENT_WORDS]);
      event.0[0] = tag;
      unsafe { notify(store, &raw mut event) };
      return;
   }
   unsafe { orig(store, channel, message) }
}
