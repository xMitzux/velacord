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

fn decode_hex_url(hex: &str) -> Option<String> {
   if hex.is_empty() || !hex.len().is_multiple_of(2) {
      return None;
   }
   let mut bytes = Vec::with_capacity(hex.len() / 2);
   for pair in hex.as_bytes().as_chunks::<2>().0 {
      let hi = (pair[0] as char).to_digit(16)?;
      let lo = (pair[1] as char).to_digit(16)?;
      bytes.push(u8::try_from((hi << 4) | lo).ok()?);
   }
   let url = String::from_utf8(bytes).ok()?;
   url.starts_with("https://").then_some(url)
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
         let decoded = unwrap_badge_url(url)?;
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
