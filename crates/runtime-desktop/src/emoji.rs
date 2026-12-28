use std::sync::OnceLock;

use phoenix_hook::image::Image;
use phoenix_sigs::locate;

use crate::{
   detour::Original,
   located::{
      self,
      LazyIndex,
   },
   switches::Flag,
};

type ReasonFn = unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize) -> u8;

const IN_A_MESSAGE: u8 = 3;
const NEEDS_NITRO: u8 = 2;
const NO_REASON: u8 = u8::MAX;

struct Context {
   argument:  usize,
   intention: usize,
}

static REASON: Original<ReasonFn> = Original::new();
static CONTEXT: OnceLock<Context> = OnceLock::new();
static UNLOCKED: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = match located::get("locate::emoji_check", || locate::emoji_check(ix)) {
      Ok(found) => found,
      Err(err) => return log::warn!("emoji check: {err}, Nitro-locked emojis stay locked"),
   };
   if !(found.context + 1..=8).contains(&found.args) {
      return log::warn!(
         "emoji check: context in argument {} of {}, Nitro-locked emojis stay locked",
         found.context,
         found.args
      );
   }
   CONTEXT.get_or_init(|| {
      Context {
         argument:  found.context,
         intention: found.intention,
      }
   });
   if unsafe { REASON.at_entry(image, found.func, reason, "emoji check") } {
      log::info!("emoji check: hooked @ {:#x}", found.func);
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
   let ask = REASON.function();
   let reason = unsafe { ask(a, b, c, d, e, f, g, h) };
   if reason == NEEDS_NITRO
      && UNLOCKED.is_on()
      && let Some(context) = CONTEXT.get()
   {
      let at = [a, b, c, d, e, f, g, h][context.argument] as *const u8;
      if unsafe { *at.byte_add(context.intention) } == IN_A_MESSAGE {
         return NO_REASON;
      }
   }
   reason
}
