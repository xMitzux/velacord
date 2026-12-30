use phoenix_hook::image::Image;
use phoenix_sigs::locate::sticker;

use crate::{
   detour::Original,
   located::{
      self,
      LazyMap,
      OrWarn,
   },
};

type RailCall = unsafe extern "C" fn(*mut Source, *const u8, u64, *const u8, usize) -> *mut Source;
type HeaderCall = unsafe extern "C" fn(*mut Source, *const Icon, *const u8) -> *mut Source;
type SourceCall = unsafe extern "C" fn(*const u8, usize) -> Source;

#[repr(C)]
struct Source([usize; 3]);

#[repr(C)]
struct Icon {
   server: u64,
   text:   *const u8,
   len:    usize,
}

static FROM_STR: Original<SourceCall> = Original::new();
static RAIL: Original<RailCall> = Original::new();
static HEADER: Original<HeaderCall> = Original::new();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("sticker::server_icons", || sticker::server_icons(ix));
   let without = "the sticker picker shows no server pictures";
   let Some(found) = found.or_warn("sticker server icons", without) else {
      return;
   };
   FROM_STR.point_at(found.from_str);
   unsafe { RAIL.at_builder(image, found.rail, rail, "sticker rail icons") };
   if unsafe { HEADER.at_builder(image, found.header, header, "sticker header icons") } {
      log::info!("sticker server icons: hooked @ {:#x}", found.header);
   }
}

const SCHEME: &[u8] = b"https://";

unsafe fn whole_address(text: *const u8, len: usize) -> bool {
   !text.is_null()
      && len > SCHEME.len()
      && unsafe { std::slice::from_raw_parts(text, SCHEME.len()) } == SCHEME
}

unsafe fn is_written(out: *mut Source, text: *const u8, len: usize) -> bool {
   let is_whole = unsafe { whole_address(text, len) };
   if is_whole {
      unsafe { out.write(FROM_STR.function()(text, len)) };
   }
   is_whole
}

unsafe extern "C" fn rail(
   out: *mut Source,
   closure: *const u8,
   server: u64,
   text: *const u8,
   len: usize,
) -> *mut Source {
   if unsafe { is_written(out, text, len) } {
      return out;
   }
   unsafe { RAIL.function()(out, closure, server, text, len) }
}

unsafe extern "C" fn header(out: *mut Source, icon: *const Icon, media: *const u8) -> *mut Source {
   let &Icon { text, len, .. } = unsafe { &*icon };
   if unsafe { is_written(out, text, len) } {
      return out;
   }
   unsafe { HEADER.function()(out, icon, media) }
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
