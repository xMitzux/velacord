use std::{
   ffi::c_void,
   panic,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::gateway::check_optimistic_delete;
use phoenix_sigs::locate::pending;

use crate::{
   detour::{
      Original,
      function_at,
   },
   located::{
      self,
      LazyIndex,
   },
};

type RecordFn = unsafe fn(*mut c_void, u64, u64, *mut u64) -> (u64, u64);
type RemoveFn = unsafe extern "C" fn(*mut c_void, u64, u64);
type TellFn = unsafe extern "C" fn(*mut c_void, *mut Told);

const IS_DELETE: u64 = u64::MAX;

#[repr(C, align(16))]
struct Told([u64; 64]);

struct Tell {
   function: TellFn,
   kind:     u64,
}

static RECORD: Original<RecordFn> = Original::new();
static REMOVE: Original<RemoveFn> = Original::new();
static REMOVE_AND_TELL: Original<RemoveFn> = Original::new();
static TELL: OnceLock<Tell> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = match located::get("pending::pending_delete", || pending::pending_delete(ix)) {
      Ok(found) => found,
      Err(err) => {
         return log::warn!("pending delete: {err}, your own deleted messages leave the screen");
      },
   };
   let hooked = unsafe {
      [
         RECORD.at_entry(image, found.record, record, "pending delete, record"),
         found
            .remove
            .is_some_and(|place| REMOVE.at_entry(image, place, remove, "pending delete, removal")),
         found.announced.is_some_and(|copy| {
            TELL.get_or_init(|| {
               Tell {
                  function: function_at(copy.notify),
                  kind:     copy.event,
               }
            });
            REMOVE_AND_TELL.at_entry(
               image,
               copy.remove,
               remove_and_tell,
               "pending delete, announced removal",
            )
         }),
      ]
   };
   log::info!(
      "pending delete: record @ {:#x}, removal @ {:x?}, hooked record, removal, announced: \
       {hooked:?}",
      found.record,
      found.remove
   );
}

fn stays(channel: u64, message: u64) -> bool {
   let known = channel != 0 && message != 0;
   known && panic::catch_unwind(|| check_optimistic_delete(channel, message)).unwrap_or(false)
}

unsafe fn record(store: *mut c_void, channel: u64, message: u64, action: *mut u64) -> (u64, u64) {
   let deletes = !action.is_null() && unsafe { action.read_unaligned() } == IS_DELETE;
   if deletes && stays(channel, message) {
      return (0, 0);
   }
   let record = RECORD.function();
   unsafe { record(store, channel, message, action) }
}

unsafe extern "C" fn remove(store: *mut c_void, channel: u64, message: u64) {
   if !stays(channel, message) {
      let remove = REMOVE.function();
      unsafe { remove(store, channel, message) }
   }
}

unsafe extern "C" fn remove_and_tell(store: *mut c_void, channel: u64, message: u64) {
   match TELL.get() {
      Some(tell) if stays(channel, message) => {
         let mut told = Told([0; 64]);
         told.0[0] = tell.kind;
         unsafe { (tell.function)(store, &raw mut told) }
      },
      _ => {
         let remove = REMOVE_AND_TELL.function();
         unsafe { remove(store, channel, message) }
      },
   }
}
