use std::ffi::c_void;

use phoenix_hook::image::Image;
use phoenix_sigs::locate;

use crate::{
   detour::{
      Original,
      guarded,
   },
   gpui,
   host::text_at,
   located::{
      self,
      LazyIndex,
   },
};

#[repr(C)]
#[derive(Clone, Copy)]
struct Pending {
   data:   *mut c_void,
   vtable: *const c_void,
}

type Fetch =
   unsafe fn(*const c_void, *const u8, usize, usize, usize, usize, usize, usize) -> Pending;

static FETCH: Original<Fetch> = Original::new();

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = located::get("locate::media_fetch", || {
      let fetch = locate::media_fetch(ix)?;
      Ok(fetch.start)
   });
   let target = match found {
      Ok(target) => target,
      Err(err) => {
         log::warn!("desktop badges: {err}, custom badge icons disabled");
         return;
      },
   };
   let what = "desktop badges: media_fetch hook failed";
   if unsafe { FETCH.at_entry(image, target, fetch, what) } {
      log::info!("desktop badges: hooked libdiscord_media::fetch @ {target:#x}");
   }
}

const BADGE: &str = "/badge-icons/phx_u_";
const LONGEST: usize = 8192;

#[expect(
   clippy::too_many_arguments,
   reason = "Discord's own function takes them all"
)]
unsafe fn fetch(
   media: *const c_void,
   url: *const u8,
   len: usize,
   most_bytes: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
) -> Pending {
   let real = guarded(|| {
      let len = Some(len).filter(|len| (BADGE.len() + 1..=LONGEST).contains(len))?;
      let real = real_url(unsafe { text_at(url, len) }?)?;
      Some(gpui::intern_str(&real))
   });
   let (url, len) = real
      .flatten()
      .map_or((url, len), |real| (real.as_ptr(), real.len()));
   unsafe { FETCH.function()(media, url, len, most_bytes, a4, a5, a6, a7) }
}

fn real_url(url: &str) -> Option<String> {
   badge_url(url).or_else(|| chosen_picture_url(url))
}

fn badge_url(url: &str) -> Option<String> {
   let (_, rest) = url.split_once(BADGE)?;
   let (hex, _) = rest.split_once(['.', '?', '#']).unwrap_or((rest, ""));
   let real = String::from_utf8(from_hex(hex)?).ok()?;
   real.starts_with("https://").then_some(real)
}

fn chosen_picture_url(url: &str) -> Option<String> {
   const PLACES: [&str; 2] = ["discordapp.com/avatars/", "discordapp.com/banners/"];
   const MARK: &[u8] = b"vela";
   const HASH: usize = 32;

   let (_, path) = PLACES.iter().find_map(|place| url.split_once(place))?;
   let (_, file) = path.split_once('/')?;
   let hash = file.split(['.', '?', '#', '/']).next()?;
   let hash = hash.strip_prefix("a_").unwrap_or(hash);
   let bytes = from_hex(hash).filter(|_| hash.len() == HASH)?;
   let (&length, rest) = bytes.strip_prefix(MARK)?.split_first()?;
   let (id, empty) = rest.split_at_checked(usize::from(length))?;
   let is_id = (5..=10).contains(&id.len())
      && id.iter().all(u8::is_ascii_alphanumeric)
      && empty.iter().all(|&byte| byte == 0);
   let id = str::from_utf8(id).ok().filter(|_| is_id)?;
   Some(format!("https://i.imgur.com/{id}.gif"))
}

fn from_hex(hex: &str) -> Option<Vec<u8>> {
   let digits = hex.chars().map(|digit| digit.to_digit(16));
   let digits = digits.collect::<Option<Vec<_>>>()?;
   let (pairs, []) = digits.as_chunks() else {
      return None;
   };
   let bytes = pairs
      .iter()
      .map(|&[high, low]| u8::try_from(high << 4 | low));
   bytes.collect::<Result<_, _>>().ok()
}

#[cfg(test)]
mod tests {
   use phoenix_runtime::shared::hex;

   use super::*;

   fn wrapped(url: &str) -> String {
      let hex = hex(url.as_bytes());
      format!("https://cdn.discordapp.com/badge-icons/phx_u_{hex}.png?size=64")
   }

   fn picture_hash(id: &str) -> String {
      let mut bytes = b"vela".to_vec();
      bytes.push(u8::try_from(id.len()).unwrap());
      bytes.extend(id.bytes());
      bytes.resize(16, 0);
      hex(&bytes)
   }

   #[test]
   fn a_badge_leads_to_its_own_picture() {
      let real = "https://badges.example.org/icon.png";
      assert_eq!(real_url(&wrapped(real)).as_deref(), Some(real));
      let upper = wrapped(real)
         .replace("68747470", "6874747 0")
         .replace(' ', "");
      assert_eq!(real_url(&upper).as_deref(), Some(real));
   }

   #[test]
   fn a_badge_never_leads_to_an_open_or_broken_address() {
      assert_eq!(real_url(&wrapped("http://example.org/a.png")), None);
      for rest in [
         "badge-icons/phx_u_zz.png",
         "badge-icons/phx_u_.png",
         "badge-icons/phx_u_687.png",
         "badge-icons/normal.png",
      ] {
         assert_eq!(
            real_url(&format!("https://cdn.discordapp.com/{rest}")),
            None
         );
      }
   }

   #[test]
   fn a_chosen_picture_comes_from_imgur() {
      let hash = picture_hash("bYGGXnq");
      for file in [
         format!("avatars/123/{hash}.webp?size=80"),
         format!("avatars/123/a_{hash}.gif?size=80"),
         format!("banners/123/{hash}.png"),
      ] {
         let url = format!("https://cdn.discordapp.com/{file}");
         assert_eq!(
            real_url(&url).as_deref(),
            Some("https://i.imgur.com/bYGGXnq.gif")
         );
      }
   }

   #[test]
   fn real_avatars_and_odd_names_stay_with_discord() {
      let mut not_empty = picture_hash("bYGGXnq");
      not_empty.replace_range(31.., "1");
      for hash in [
         "5f4dcc3b5aa765d61d8327deb882cf99",
         &picture_hash("../../evil"),
         &picture_hash("abcd"),
         &not_empty,
         &picture_hash("bYGGXnq")[..30],
         "76656c61",
         "phx_u_00",
      ] {
         let url = format!("https://cdn.discordapp.com/avatars/123/{hash}.png?size=80");
         assert_eq!(real_url(&url), None, "{hash}");
      }
      let elsewhere = format!(
         "https://cdn.discordapp.com/icons/123/{}.png",
         picture_hash("bYGGXnq")
      );
      assert_eq!(real_url(&elsewhere), None);
   }
}
