use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
   atomic::{
      AtomicUsize,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::voice_card::status;

use crate::gpui::SharedString;

type BuildFn = unsafe extern "C" fn(*mut u8, usize) -> usize;

const SEPARATOR: &str = " \u{b7} ";

static BUILD: OnceLock<BuildFn> = OnceLock::new();
static TEXT_AT: AtomicUsize = AtomicUsize::new(0);
static NOTE: Mutex<Option<String>> = Mutex::new(None);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("voice_card::status", || status(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("voice card: {err}");
         return;
      },
   };
   TEXT_AT.store(found.text_at, Ordering::Relaxed);
   if let Some(original) =
      unsafe { crate::hook_call::<BuildFn>(image, found.status_built, built as *const () as usize, "voice card") }
   {
      let _ = BUILD.set(original);
      log::info!("voice card: hooked {found:x?}");
   }
}

pub fn set_note(note: Option<String>) -> bool {
   if BUILD.get().is_none() {
      return false;
   }
   let mut current = NOTE.lock().unwrap_or_else(PoisonError::into_inner);
   if *current != note {
      *current = note;
      drop(current);
      crate::accessories::invalidate_discord_windows();
   }
   true
}

unsafe extern "C" fn built(args: *mut u8, cx: usize) -> usize {
   let Some(original) = BUILD.get() else {
      return 0;
   };
   let note = NOTE.lock().unwrap_or_else(PoisonError::into_inner).clone();
   if let Some(note) = note
      && !args.is_null()
   {
      let _ = std::panic::catch_unwind(|| unsafe { append(args.add(TEXT_AT.load(Ordering::Relaxed)), &note) });
   }
   unsafe { original(args, cx) }
}

unsafe fn append(field: *mut u8, note: &str) {
   const MOST: usize = 4096;
   let text = field.cast::<SharedString>();
   let (tag, ptr, len) = unsafe {
      let old = text.read_unaligned();
      (old.tag, old.ptr, old.len)
   };
   if ptr.is_null() || len > MOST {
      return;
   }
   let bytes = match tag {
      SharedString::STATIC => unsafe { std::slice::from_raw_parts(ptr, len) },
      SharedString::ARC => unsafe { std::slice::from_raw_parts(ptr.add(16), len) },
      _ => return,
   };
   let Ok(old) = std::str::from_utf8(bytes) else {
      return;
   };
   let joined = format!("{old}{SEPARATOR}{note}");
   if tag == SharedString::ARC {
      let strong = unsafe { &*ptr.cast::<std::sync::atomic::AtomicUsize>() };
      let _ = strong.try_update(Ordering::AcqRel, Ordering::Acquire, |count| (count > 1).then(|| count - 1));
   }
   unsafe { text.write_unaligned(SharedString::from_str(&joined)) };
}
