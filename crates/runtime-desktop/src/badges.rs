use std::{
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   slice,
   str,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate;

use crate::gpui;

const MARKER: &str = "/badge-icons/phx_u_";
const PICTURE_PLACES: [&str; 2] = ["discordapp.com/avatars/", "discordapp.com/banners/"];
const PICTURE_MARK: &[u8] = b"vela";

#[repr(C)]
#[derive(Clone, Copy)]
struct RawPinnedFuture {
   data:   *mut c_void,
   vtable: *const c_void,
}

type MediaFetchFn = unsafe fn(
   *const c_void,
   *const u8,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> RawPinnedFuture;

static ORIG_MEDIA_FETCH: OnceLock<MediaFetchFn> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let func = match crate::located::get("locate::media_fetch", || {
      locate::media_fetch(ix).map(|func| func.start)
   }) {
      Ok(func) => func,
      Err(err) => {
         log::warn!("desktop badges: {err}, custom badge icons disabled");
         return;
      },
   };
   let trampoline =
      match unsafe { image.hook_entry(func, media_fetch_detour as *const () as usize) } {
         Ok(trampoline) => trampoline,
         Err(err) => {
            log::warn!("desktop badges: media_fetch hook failed: {err}");
            return;
         },
      };
   let orig = unsafe { std::mem::transmute::<usize, MediaFetchFn>(trampoline) };
   let _ = ORIG_MEDIA_FETCH.set(orig);
   log::info!("desktop badges: hooked libdiscord_media::fetch @ {func:#x}");
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
   if hex.is_empty() || !hex.len().is_multiple_of(2) {
      return None;
   }
   let mut bytes = Vec::with_capacity(hex.len() / 2);
   for pair in hex.as_bytes().as_chunks::<2>().0 {
      let hi = (pair[0] as char).to_digit(16)?;
      let lo = (pair[1] as char).to_digit(16)?;
      bytes.push(u8::try_from((hi << 4) | lo).ok()?);
   }
   Some(bytes)
}

fn decode_hex_url(hex: &str) -> Option<String> {
   let url = String::from_utf8(decode_hex(hex)?).ok()?;
   url.starts_with("https://").then_some(url)
}

fn chosen_picture_url(url: &str) -> Option<String> {
   let (_, path) = PICTURE_PLACES
      .iter()
      .find_map(|place| url.split_once(place))?;
   let (_, file) = path.split_once('/')?;
   let hash = file.split(['.', '?', '#', '/']).next()?;
   let hash = hash.strip_prefix("a_").unwrap_or(hash);
   if hash.len() != 32 {
      return None;
   }
   let bytes = decode_hex(hash)?;
   let (&length, rest) = bytes.strip_prefix(PICTURE_MARK)?.split_first()?;
   let (id, empty) = rest.split_at_checked(usize::from(length))?;
   let fits = (5..=10).contains(&id.len())
      && id.iter().all(u8::is_ascii_alphanumeric)
      && empty.iter().all(|&byte| byte == 0);
   let id = str::from_utf8(id).ok().filter(|_| fits)?;
   Some(format!("https://i.imgur.com/{id}.gif"))
}

fn unwrap_badge_url(url: &str) -> Option<String> {
   let pos = url.find(MARKER)?;
   let rest = &url[pos + MARKER.len()..];
   let hex = rest.split(['.', '?', '#']).next().unwrap_or(rest);
   decode_hex_url(hex)
}

unsafe fn media_fetch_detour(
   this: *const c_void,
   url_ptr: *const u8,
   url_len: usize,
   max_bytes: usize,
   extra0: usize,
   extra1: usize,
   extra2: usize,
   extra3: usize,
) -> RawPinnedFuture {
   let orig = ORIG_MEDIA_FETCH
      .get()
      .copied()
      .expect("media_fetch_detour only runs after install");

   let rewritten = if !url_ptr.is_null() && url_len > MARKER.len() && url_len <= 8192 {
      panic::catch_unwind(AssertUnwindSafe(|| {
         let bytes = unsafe { slice::from_raw_parts(url_ptr, url_len) };
         let url = str::from_utf8(bytes).ok()?;
         let decoded = unwrap_badge_url(url).or_else(|| chosen_picture_url(url))?;
         Some(gpui::intern_str(&decoded))
      }))
      .ok()
      .flatten()
   } else {
      None
   };

   if let Some(real_url) = rewritten {
      return unsafe {
         orig(
            this,
            real_url.as_ptr(),
            real_url.len(),
            max_bytes,
            extra0,
            extra1,
            extra2,
            extra3,
         )
      };
   }
   unsafe { orig(
         this, url_ptr, url_len, max_bytes, extra0, extra1, extra2, extra3,
      )
   }
}

#[cfg(test)]
mod tests {
   use std::fmt::Write;

   use super::*;

   #[test]
   fn unwraps_valid_https_badge_urls() {
      let real = "https://badges.equicord.org/icon.png";
      let hex = real.bytes().fold(String::new(), |mut hex, b| {
         let _ = write!(hex, "{b:02x}");
         hex
      });
      let wrapped = format!("https://cdn.discordapp.com/badge-icons/phx_u_{hex}.png?size=64");
      assert_eq!(unwrap_badge_url(&wrapped).as_deref(), Some(real));
   }

   fn picture_hash(id: &str) -> String {
      let mut bytes = PICTURE_MARK.to_vec();
      bytes.push(u8::try_from(id.len()).unwrap());
      bytes.extend(id.bytes());
      bytes.resize(16, 0);
      bytes.iter().fold(String::new(), |mut hex, byte| {
         let _ = write!(hex, "{byte:02x}");
         hex
      })
   }

   #[test]
   fn a_chosen_picture_comes_from_imgur() {
      let hash = picture_hash("bYGGXnq");
      for url in [
         format!("https://cdn.discordapp.com/avatars/123/{hash}.webp?size=80"),
         format!("https://cdn.discordapp.com/avatars/123/a_{hash}.gif?size=80"),
         format!("https://cdn.discordapp.com/banners/123/{hash}.png"),
      ] {
         assert_eq!(chosen_picture_url(&url).as_deref(), Some("https://i.imgur.com/bYGGXnq.gif"));
      }
   }

   #[test]
   fn real_avatars_and_odd_names_stay_with_discord() {
      let odd = picture_hash("../../evil");
      for hash in ["5f4dcc3b5aa765d61d8327deb882cf99", odd.as_str(), "76656c61", "phx_u_00"] {
         let url = format!("https://cdn.discordapp.com/avatars/123/{hash}.png?size=80");
         assert_eq!(chosen_picture_url(&url), None);
      }
      let elsewhere = format!("https://cdn.discordapp.com/icons/123/{}.png", picture_hash("bYGGXnq"));
      assert_eq!(chosen_picture_url(&elsewhere), None);
   }

   #[test]
   fn rejects_non_https_or_malformed_badge_urls() {
      let http = "http://example.com/a.png";
      let hex = http.bytes().fold(String::new(), |mut hex, b| {
         let _ = write!(hex, "{b:02x}");
         hex
      });
      let wrapped = format!("https://cdn.discordapp.com/badge-icons/phx_u_{hex}.png");
      assert_eq!(unwrap_badge_url(&wrapped), None);
      assert_eq!(
         unwrap_badge_url("https://cdn.discordapp.com/badge-icons/phx_u_zz.png"),
         None
      );
      assert_eq!(
         unwrap_badge_url("https://cdn.discordapp.com/badge-icons/normal.png"),
         None
      );
   }
}
