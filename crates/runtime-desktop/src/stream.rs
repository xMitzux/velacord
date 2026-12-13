use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::stream::{
   HdGate,
   STREAM_FEATURES,
};

type GateFn = unsafe extern "C" fn(*const u8, u8) -> u8;
type PerksFn = unsafe extern "C" fn(*mut u8, *const u8) -> *mut u8;

static UNLOCKED: AtomicBool = AtomicBool::new(false);
static GATE: OnceLock<(GateFn, bool)> = OnceLock::new();
static PERKS: OnceLock<(PerksFn, u8, u8)> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::STREAM_QUALITY.get(ix) {
      Ok(found) => found,
      Err(err) => return log::warn!("stream quality: {err}"),
   };
   let (target, feature) = match found.hd {
      HdGate::Check(at) => (at, false),
      HdGate::Feature(at) => (at, true),
   };
   if let Some(original) =
      unsafe { crate::hook::<GateFn>(image, target, gate as *const () as usize, "stream hd") }
   {
      let _ = GATE.set((original, feature));
   }
   let perks_hook = unsafe {
      crate::hook_sret::<PerksFn>(
         image,
         found.perks,
         perks as *const () as usize,
         "stream perks",
      )
   };
   if let Some(original) = perks_hook {
      let _ = PERKS.set((original, found.stream_mid, found.stream_high));
   }
}

pub fn ready() -> bool {
   GATE.get().is_some() && PERKS.get().is_some()
}

pub fn unlock(on: bool) {
   UNLOCKED.store(on, Ordering::Release);
}

extern "C" fn gate(ctx: *const u8, arg: u8) -> u8 {
   let &(original, feature) = GATE.wait();
   if UNLOCKED.load(Ordering::Acquire) && (!feature || STREAM_FEATURES.contains(&arg)) {
      return 1;
   }
   unsafe { original(ctx, arg) }
}

extern "C" fn perks(out: *mut u8, store: *const u8) -> *mut u8 {
   let &(original, mid, high) = PERKS.wait();
   let built = unsafe { original(out, store) };
   if UNLOCKED.load(Ordering::Acquire) && !built.is_null() {
      unsafe {
         built.add(usize::from(mid)).write(1);
         built.add(usize::from(high)).write(1);
      }
   }
   built
}
