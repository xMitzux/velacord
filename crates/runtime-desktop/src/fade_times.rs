use phoenix_hook::image::Image;
use phoenix_sigs::locate::fade_times;

use crate::{
   detour::Original,
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   switches::Flag,
};

type SkipsMotionCall = unsafe extern "C" fn(*mut u8) -> bool;

static ASKED_BY_NEW: Original<SkipsMotionCall> = Original::new();
static ASKED_BY_DELETED: Original<SkipsMotionCall> = Original::new();
static STILL: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let Some(calls) = located::get("message_fade::message_fade", || fade_times::fade_times(ix))
      .or_warn("message fade", "")
   else {
      return;
   };
   let both = unsafe {
      ASKED_BY_NEW.at_call(
         image,
         calls.arrival,
         skips_motion,
         "message fade, new messages",
      ) && ASKED_BY_DELETED.at_call(
         image,
         calls.deletion,
         skips_motion,
         "message fade, deleted messages",
      )
   };
   if both {
      log::info!(
         "message fade: hooked both calls, {:#x} and {:#x}",
         calls.arrival,
         calls.deletion
      );
   }
}

pub fn ready() -> bool {
   ASKED_BY_DELETED.is_hooked()
}

pub fn enable(on: bool) {
   STILL.turn(on);
}

extern "C" fn skips_motion(app: *mut u8) -> bool {
   STILL.is_on() || unsafe { ASKED_BY_NEW.function()(app) }
}
