use std::{
   ffi::c_void,
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::calls;

type CallButtonsFn = unsafe extern "C" fn(*mut usize, *const c_void, u64) -> *mut usize;

static HIDDEN: AtomicBool = AtomicBool::new(false);
static ORIGINAL: OnceLock<(CallButtonsFn, usize)> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("calls::call_buttons", || calls::call_buttons(ix)) {
      Ok(found) => found,
      Err(err) => return log::warn!("call buttons: {err}, the call buttons stay"),
   };
   let hooked = unsafe {
      crate::hook_sret::<CallButtonsFn>(
         image,
         found.func,
         detour as *const () as usize,
         "call buttons",
      )
   };
   if let Some(original) = hooked {
      let _ = ORIGINAL.set((original, found.video));
   }
}

pub fn ready() -> bool {
   ORIGINAL.get().is_some()
}

pub fn hide(on: bool) {
   if HIDDEN.swap(on, Ordering::AcqRel) != on {
      crate::accessories::invalidate_discord_windows();
   }
}

unsafe extern "C" fn detour(out: *mut usize, client: *const c_void, channel: u64) -> *mut usize {
   let &(original, video) = ORIGINAL.wait();
   if !HIDDEN.load(Ordering::Acquire) {
      return unsafe { original(out, client, channel) };
   }
   unsafe {
      out.write(usize::MAX);
      out.byte_add(video).write(usize::MAX);
   }
   out
}
