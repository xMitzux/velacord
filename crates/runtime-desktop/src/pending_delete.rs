use std::{
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::gateway::look_for_early_delete;
use phoenix_sigs::locate::pending;

use crate::{
   detour::{
      Original,
      function_at,
      guarded,
   },
   located::{
      self,
      LazyMap,
      OrWarn,
   },
};

type RecordCall = unsafe fn(*mut c_void, u64, u64, *mut u64) -> (u64, u64);
type RemoveCall = unsafe extern "C" fn(*mut c_void, u64, u64);
type TellCall = unsafe extern "C" fn(*mut c_void, *mut Told);

const IS_DELETE: u64 = u64::MAX;

#[repr(C, align(16))]
struct Told([u64; 64]);

struct Tell {
   function: TellCall,
   kind:     u64,
}

static RECORD: Original<RecordCall> = Original::new();
static REMOVE: Original<RemoveCall> = Original::new();
static REMOVE_AND_TELL: Original<RemoveCall> = Original::new();
static TELL: OnceLock<Tell> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("pending::pending_delete", || pending::pending_delete(ix));
   let without = "messages you delete yourself aren't kept in view";
   let Some(found) = found.or_warn("pending delete", without) else {
      return;
   };
   let hooked = unsafe {
      [
         RECORD.at_entry(image, found.record, record, "own deletions, noted"),
         found
            .remove
            .is_some_and(|place| REMOVE.at_entry(image, place, remove, "own deletions, taken out")),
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
   channel != 0 && message != 0 && guarded(|| look_for_early_delete(channel, message)) == Some(true)
}

unsafe fn record(store: *mut c_void, channel: u64, message: u64, action: *mut u64) -> (u64, u64) {
   if !action.is_null()
      && unsafe { action.read_unaligned() } == IS_DELETE
      && stays(channel, message)
   {
      (0, 0)
   } else {
      unsafe { RECORD.function()(store, channel, message, action) }
   }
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
