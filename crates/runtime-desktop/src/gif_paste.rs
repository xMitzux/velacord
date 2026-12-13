use std::sync::{
   OnceLock,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::gif_picker;

type SendFn =
   unsafe extern "C" fn(usize, usize, *const RawString, usize, usize, usize, usize, usize);

#[repr(C)]
struct RawString {
   cap: usize,
   ptr: *const u8,
   len: usize,
}

const LINK_MAX: usize = 4096;

static ON: AtomicBool = AtomicBool::new(false);
static SEND: OnceLock<SendFn> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let func = match crate::located::get("gif_picker::gif_send", || gif_picker::gif_send(ix)) {
      Ok(func) => func,
      Err(err) => {
         log::warn!("gif paste: {err}");
         return;
      },
   };
   if let Some(original) =
      unsafe { crate::hook::<SendFn>(image, func, send as *const () as usize, "gif send") }
   {
      let _ = SEND.set(original);
      log::info!("gif paste: hooked the send @ {func:#x}");
   }
}

pub fn ready() -> bool {
   SEND.get().is_some() && crate::composer::input::located()
}

pub fn enable(on: bool) {
   ON.store(on, Ordering::Release);
}

unsafe fn read(link: *const RawString) -> Option<String> {
   if link.is_null() {
      return None;
   }
   let raw = unsafe { link.read() };
   if raw.ptr.is_null() || raw.len > LINK_MAX || raw.len > raw.cap {
      return None;
   }
   let bytes = unsafe { std::slice::from_raw_parts(raw.ptr, raw.len) };
   let text = std::str::from_utf8(bytes).ok()?;
   text.starts_with("https://").then(|| text.to_owned())
}

extern "C" fn send(
   pane: usize,
   a1: usize,
   link: *const RawString,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
) {
   let original = *SEND.wait();
   let pasted = ON.load(Ordering::Acquire)
      && std::panic::catch_unwind(|| {
         let Some(text) = (unsafe { read(link) }) else {
            log::warn!("gif paste: no link where expected");
            return false;
         };
         let Some(channel) = crate::composer::input::drawn_channel() else {
            return false;
         };
         crate::composer::input::queue(channel, &format!("{text} "));
         true
      })
      .unwrap_or(false);
   if pasted {
      return;
   }
   unsafe { original(pane, a1, link, a3, a4, a5, a6, a7) };
}
