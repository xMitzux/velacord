use std::sync::OnceLock;

use phoenix_hook::image::Image;
use phoenix_sigs::locate;

use crate::{
   detour::Original,
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   switches::Flag,
};

type ReasonCall =
   unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize) -> u8;

const IN_A_MESSAGE: u8 = 3;
const NITRO_ONLY: u8 = 2;
const NO_REASON: u8 = u8::MAX;

struct Context {
   argument: usize,
   wants:    usize,
}

static CAUSE: Original<ReasonCall> = Original::new();
static CONTEXT: OnceLock<Context> = OnceLock::new();
static UNLOCKED: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let Some(found) = located::get("locate::emoji_check", || locate::emoji_check(ix))
      .or_warn("emoji check", "emojis that need Nitro stay locked")
   else {
      return;
   };
   if !(found.context + 1..=8).contains(&found.args) {
      return log::warn!(
         "emoji check: argument {} of {} holds the context, emojis that need Nitro stay locked",
         found.context,
         found.args
      );
   }
   CONTEXT.get_or_init(|| {
      Context {
         argument: found.context,
         wants:    found.wants,
      }
   });
   if unsafe { CAUSE.at_entry(image, found.func, reason, "emoji check") } {
      log::info!("emoji check: following it at {:#x}", found.func);
   }
}

pub fn unlock(on: bool) {
   UNLOCKED.turn(on);
}

unsafe extern "C" fn reason(
   a: usize,
   b: usize,
   c: usize,
   d: usize,
   e: usize,
   f: usize,
   g: usize,
   h: usize,
) -> u8 {
   let ask = CAUSE.function();
   let reason = unsafe { ask(a, b, c, d, e, f, g, h) };
   if reason == NITRO_ONLY
      && UNLOCKED.is_on()
      && let Some(context) = CONTEXT.get()
   {
      let at = [a, b, c, d, e, f, g, h][context.argument] as *const u8;
      if unsafe { *at.byte_add(context.wants) } == IN_A_MESSAGE {
         return NO_REASON;
      }
   }
   reason
}
