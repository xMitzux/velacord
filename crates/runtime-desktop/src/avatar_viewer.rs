use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::media_viewer::AvatarViewer;

type BuildFn = unsafe extern "C" fn(*mut u8, usize, usize, usize, usize) -> *mut u8;

static ORIGINAL: OnceLock<BuildFn> = OnceLock::new();
static FOUND: OnceLock<AvatarViewer> = OnceLock::new();
static UNLOCKED: AtomicBool = AtomicBool::new(false);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::AVATAR_VIEWER.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("avatar viewer: {err}, avatars stay locked");
         return;
      },
   };
   let _ = FOUND.set(found);
   if let Some(original) = unsafe {
      crate::hook_sret::<BuildFn>(
         image,
         found.build,
         build as *const () as usize,
         "avatar viewer",
      )
   } {
      let _ = ORIGINAL.set(original);
      log::info!("avatar viewer: hooked the builder @ {:#x}", found.build);
   }
}

pub fn ready() -> bool {
   ORIGINAL.get().is_some()
}

pub fn unlock(on: bool) {
   UNLOCKED.store(on, Ordering::Release);
}

extern "C" fn build(
   out: *mut u8,
   url: usize,
   len: usize,
   animated: usize,
   options: usize,
) -> *mut u8 {
   let original = *ORIGINAL.wait();
   let returned = unsafe { original(out, url, len, animated, options) };
   if UNLOCKED.load(Ordering::Acquire)
      && !returned.is_null()
      && let Some(found) = FOUND.get()
   {
      unsafe { open_up(returned, found) };
   }
   returned
}

const unsafe fn open_up(start: *mut u8, found: &AvatarViewer) {
   unsafe {
      start.offset(found.hide_options).write(0);
      let item = start.offset(found.items).cast::<*mut u8>().read_unaligned();
      if !item.is_null() {
         item.offset(found.copy).write(1);
         item.offset(found.save).write(1);
      }
   }
}
