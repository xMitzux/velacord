use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate;

type CheckFn = unsafe extern "C" fn(
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> u8;

const ARGS: usize = 8;

const CHAT: u8 = 3;
const PREMIUM_LOCKED: u8 = 2;
const USABLE: u8 = 0xFF;

static UNLOCKED: AtomicBool = AtomicBool::new(false);
static WASM_UNLOCKED: AtomicBool = AtomicBool::new(false);
static CHECK: OnceLock<(CheckFn, usize, usize)> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("locate::emoji_check", || locate::emoji_check(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("emoji check: {err}, Nitro-locked emojis stay locked");
         return;
      },
   };
   if found.args > ARGS || found.context >= found.args {
      log::warn!(
         "emoji check: {} arguments with the context at {}, Nitro-locked emojis stay locked",
         found.args,
         found.context
      );
      return;
   }
   let trampoline =
      match unsafe { image.hook_entry(found.func, unavailable_reason as *const () as usize) } {
         Ok(trampoline) => trampoline,
         Err(err) => {
            log::warn!("emoji check: {err}");
            return;
         },
      };
   let original = unsafe { std::mem::transmute::<usize, CheckFn>(trampoline) };
   let _ = CHECK.set((original, found.context, found.intention));
   log::info!("emoji check: hooked @ {:#x}", found.func);
}

pub fn unlock(on: bool) {
   UNLOCKED.store(on, Ordering::Release);
}

pub fn unlock_wasm(on: bool) {
   WASM_UNLOCKED.store(on, Ordering::Release);
}

extern "C" fn unavailable_reason(
   a0: usize,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
) -> u8 {
   let &(original, slot, intention) = CHECK.wait();
   let reason = unsafe { original(a0, a1, a2, a3, a4, a5, a6, a7) };
   let unlocked = UNLOCKED.load(Ordering::Acquire) || WASM_UNLOCKED.load(Ordering::Acquire);
   if reason != PREMIUM_LOCKED || !unlocked {
      return reason;
   }
   let context = [a0, a1, a2, a3, a4, a5, a6, a7][slot] as *const u8;
   if unsafe { *context.add(intention) } == CHAT {
      USABLE
   } else {
      reason
   }
}
