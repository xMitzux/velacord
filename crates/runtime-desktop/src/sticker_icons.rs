use std::sync::OnceLock;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::sticker;

type RailFn = unsafe extern "C" fn(*mut Source, *const u8, u64, *const u8, usize) -> *mut Source;
type HeaderFn = unsafe extern "C" fn(*mut Source, *const Icon, *const u8) -> *mut Source;
type SourceFn = unsafe extern "C" fn(*const u8, usize) -> Source;

#[repr(C)]
struct Source([usize; 3]);

#[repr(C)]
struct Icon {
   server: u64,
   text:   *const u8,
   len:    usize,
}

static FROM_STR: OnceLock<SourceFn> = OnceLock::new();
static RAIL: OnceLock<RailFn> = OnceLock::new();
static HEADER: OnceLock<HeaderFn> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("sticker::server_icons", || sticker::server_icons(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("sticker server icons: {err}, the sticker picker shows no server pictures");
         return;
      },
   };
   let _ = FROM_STR.set(unsafe { std::mem::transmute::<usize, SourceFn>(found.from_str) });
   if let Some(original) = unsafe {
      crate::hook_sret::<RailFn>(
         image,
         found.rail,
         rail as *const () as usize,
         "sticker rail icons",
      )
   } {
      let _ = RAIL.set(original);
   }
   if let Some(original) = unsafe {
      crate::hook_sret::<HeaderFn>(
         image,
         found.header,
         header as *const () as usize,
         "sticker header icons",
      )
   } {
      let _ = HEADER.set(original);
      log::info!("sticker server icons: hooked @ {:#x}", found.header);
   }
}

const SCHEME: &[u8] = b"https://";

unsafe fn whole_address(text: *const u8, len: usize) -> bool {
   !text.is_null()
      && len > SCHEME.len()
      && unsafe { std::slice::from_raw_parts(text, SCHEME.len()) } == SCHEME
}

unsafe extern "C" fn rail(
   out: *mut Source,
   closure: *const u8,
   server: u64,
   text: *const u8,
   len: usize,
) -> *mut Source {
   if unsafe { whole_address(text, len) } {
      unsafe { out.write(FROM_STR.wait()(text, len)) };
      return out;
   }
   unsafe { RAIL.wait()(out, closure, server, text, len) }
}

unsafe extern "C" fn header(out: *mut Source, icon: *const Icon, media: *const u8) -> *mut Source {
   let &Icon { text, len, .. } = unsafe { &*icon };
   if unsafe { whole_address(text, len) } {
      unsafe { out.write(FROM_STR.wait()(text, len)) };
      return out;
   }
   unsafe { HEADER.wait()(out, icon, media) }
}

#[cfg(test)]
mod tests {
   use super::whole_address;

   #[test]
   fn only_a_whole_address_is_taken_as_it_is() {
      let whole = |text: &str| unsafe { whole_address(text.as_ptr(), text.len()) };
      assert!(whole("https://cdn.discordapp.com/icons/1/abc.webp?size=48"));
      assert!(!whole("0123456789abcdef0123456789abcdef"));
      assert!(!whole("a_0123456789abcdef0123456789abcdef"));
      assert!(!whole("https://"));
      assert!(!whole(""));
      assert!(!unsafe { whole_address(std::ptr::null(), 0) });
   }
}
