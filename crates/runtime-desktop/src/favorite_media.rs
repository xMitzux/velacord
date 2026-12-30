use std::{
   cell::Cell,
   sync::{
      Mutex,
      OnceLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::favorite_media::FavoriteMedia;

use self::media::{
   Favorite,
   NONE,
   Promoted,
   http_text,
   is_still,
   size_at,
};
use crate::{
   detour::Original,
   host::{
      Parts,
      WORD,
      nth_word,
   },
   located::{
      FAVORITE_MEDIA,
      LazyMap,
   },
   switches::{
      Flag,
      ForNow,
      locked,
   },
};

mod media;
mod poster;
mod star;
mod video;

type BuildMenuCall = unsafe extern "C" fn(*mut u8, usize, usize, usize, usize) -> *mut u8;
type AnimatedCall = unsafe extern "C" fn(*const u8, usize, *const u8, usize, u8) -> bool;
type StarCall = unsafe extern "C" fn(
   out: *mut u8,
   place: usize,
   favorite: *const u8,
   id: usize,
   format: u8,
   is_allowed: u8,
   is_chosen: u8,
   app: usize,
) -> *mut u8;
type ClickableCall =
   unsafe extern "C" fn(builder: usize, is_clickable: u8, held: *const usize) -> usize;
type HeldClickableCall = unsafe extern "C" fn(builder: usize, held: *const usize) -> usize;

static BUILD: Original<BuildMenuCall> = Original::new();
static IS_ANIMATED: Original<AnimatedCall> = Original::new();
static STAR: Original<StarCall> = Original::new();
static CLICKABLE: Original<ClickableCall> = Original::new();
static HELD_CLICKABLE: Original<HeldClickableCall> = Original::new();
static FOUND: OnceLock<FavoriteMedia> = OnceLock::new();
static IS_ON: Flag = Flag::off();
static PROMOTED: Mutex<Promoted> = Mutex::new(Promoted::none());

thread_local! {
   static DRAWN: Cell<Option<Drawn>> = const { Cell::new(None) };
}

fn found_and_on() -> Option<&'static FavoriteMedia> {
   FOUND.get().filter(|_| IS_ON.is_on())
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = match FAVORITE_MEDIA.get(ix) {
      Ok(found) => FOUND.get_or_init(|| found),
      Err(err) => return log::warn!("trouble with favorite media: {err}"),
   };
   unsafe {
      if found.draw.is_long {
         LONG_DRAW.at_builder(
            image,
            found.draw.func,
            long_drawn,
            "drawing of favorite media",
         );
      } else {
         DRAW.at_builder(image, found.draw.func, drawn, "drawing of favorite media");
      }
      if found.click.item.is_some() {
         let what = "clicks on favorite media";
         HELD_CLICKABLE.at_builder(image, found.click.func, held_clickable, what);
      } else {
         CLICKABLE.at_builder(
            image,
            found.click.func,
            clickable,
            "clicks on favorite media",
         );
      }
      video::install(image, found);
      poster::install(image, found);
      BUILD.at_builder(image, found.build, built, "favorite media");
      for call in found.animated {
         IS_ANIMATED.at_call(image, call, is_animated, "movement in favorite media");
      }
      STAR.at_builder(
         image,
         found.star.make,
         star_made,
         "extras on favorite media",
      );
   }
   if ready() {
      log::info!("star on pictures: ready");
   }
}

pub fn ready() -> bool {
   BUILD.is_hooked()
      && IS_ANIMATED.is_hooked()
      && STAR.is_hooked()
      && (DRAW.is_hooked() || LONG_DRAW.is_hooked())
      && (CLICKABLE.is_hooked() || HELD_CLICKABLE.is_hooked())
}

pub fn enable(on: bool) {
   IS_ON.turn(on);
}

unsafe fn link_to_picture<'a>(item: *const u8, found: &FavoriteMedia) -> Option<&'a str> {
   let is_picture = unsafe { item.add(found.item.kind).read() } == found.picture;
   is_picture.then(|| unsafe { http_text(item.add(found.item.url)) })?
}

unsafe fn is_moved_up(item: *const u8, found: &FavoriteMedia) -> bool {
   let url = (!item.is_null()).then(|| unsafe { link_to_picture(item, found) });
   url.flatten().is_some_and(|url| locked(&PROMOTED).has(url))
}

unsafe extern "C" fn built(
   out: *mut u8,
   cx: usize,
   source: usize,
   choices: usize,
   last: usize,
) -> *mut u8 {
   const MOST_ITEMS: usize = 1024;

   let items = unsafe { BUILD.function()(out, cx, source, choices, last) };
   if let Some(found) = found_and_on().filter(|_| !items.is_null()) {
      let held = unsafe { Parts::at(items) };
      if held.ptr != 0 && held.len <= held.cap.min(MOST_ITEMS) {
         for place in 0..held.len {
            unsafe { promote(held.start().add(place * found.stride), found) };
         }
      }
   }
   items
}

unsafe fn promote(item: *mut u8, found: &FavoriteMedia) {
   let has = |field| unsafe { nth_word(item, field) } != NONE;
   if !has(found.item.animation) || has(found.item.favorite) {
      return;
   }
   let [wide, tall] = found.item.size;
   let size = |field| unsafe { size_at(item.add(field)) };
   if let Some(url) = unsafe { link_to_picture(item, found) }
      && let Some(size) = size(wide).zip(size(tall))
   {
      locked(&PROMOTED).add(url);
      let favorite = Favorite::of(url, size.into(), false);
      unsafe { favorite.put(item.add(found.item.favorite), found) };
   }
}

unsafe extern "C" fn is_animated(
   url: *const u8,
   url_bytes: usize,
   proxy: *const u8,
   proxy_bytes: usize,
   flag: u8,
) -> bool {
   const LONGEST: usize = 64 * 1024;

   if unsafe { IS_ANIMATED.function()(url, url_bytes, proxy, proxy_bytes, flag) } {
      return true;
   }
   let (start, len) = if url_bytes > 0 {
      (url, url_bytes)
   } else {
      (proxy, proxy_bytes)
   };
   if !IS_ON.is_on() || start.is_null() || len > LONGEST {
      return false;
   }
   is_still(unsafe { std::slice::from_raw_parts(start, len) })
}

unsafe extern "C" fn star_made(
   out: *mut u8,
   place: usize,
   favorite: *const u8,
   id: usize,
   format: u8,
   is_allowed: u8,
   is_chosen: u8,
   app: usize,
) -> *mut u8 {
   let make = STAR.function();
   let Some(found) = found_and_on().filter(|_| !favorite.is_null()) else {
      return unsafe { make(out, place, favorite, id, format, is_allowed, is_chosen, app) };
   };
   if is_allowed == 0 && is_chosen == 0 {
      let src = unsafe { http_text(favorite.add(found.gif.src)) };
      if src.is_some_and(|src| locked(&PROMOTED).has(src)) {
         unsafe { out.cast::<u64>().write_unaligned(0) };
         return out;
      }
   }
   let format = found.star.gif;
   unsafe { make(out, place, favorite, id, format, is_allowed, is_chosen, app) }
}

unsafe extern "C" fn clickable(builder: usize, is_clickable: u8, held: *const usize) -> usize {
   let is_ours = || {
      found_and_on()
         .filter(|_| !held.is_null())
         .is_some_and(|found| unsafe {
            let item = std::ptr::with_exposed_provenance(nth_word(held.cast(), WORD));
            is_moved_up(item, found)
         })
   };
   let is_clickable = if is_clickable == 0 && is_ours() {
      1
   } else {
      is_clickable
   };
   unsafe { CLICKABLE.function()(builder, is_clickable, held) }
}

unsafe extern "C" fn held_clickable(builder: usize, held: *const usize) -> usize {
   if let Some(found) = found_and_on().filter(|_| !held.is_null())
      && let Some(place) = found.click.item
   {
      unsafe {
         let is_clickable = std::ptr::with_exposed_provenance_mut::<u8>(nth_word(held.cast(), 0));
         let item = std::ptr::with_exposed_provenance(nth_word(held.cast(), place));
         if !is_clickable.is_null() && is_clickable.read() == 0 && is_moved_up(item, found) {
            is_clickable.write(1);
         }
      }
   }
   unsafe { HELD_CLICKABLE.function()(builder, held) }
}

#[derive(Clone, Copy)]
struct Drawn {
   item:  *const u8,
   index: usize,
   size:  [f32; 2],
   place: *const u8,
}

struct Drawing;

impl Drawing {
   fn begin(media: Drawn) -> ForNow<Option<Drawn>> {
      ForNow::set(&DRAWN, Some(media))
   }
}

fn plays(item: *const u8, asked: u8) -> u8 {
   let plays_anyway = || found_and_on().is_some_and(|found| unsafe { is_moved_up(item, found) });
   if asked == 0 && plays_anyway() {
      1
   } else {
      asked
   }
}

macro_rules! drawing {
   (@flag $flag:ident) => {
      u8
   };
   ($kind:ident, $original:ident, $detour:ident, $($flag:ident),*) => {
      type $kind = unsafe extern "C" fn(
         usize, usize, *const u8, f32, f32, f32, usize, u8, u8, u8, u8, u8, u8, usize, usize,
         $(drawing!(@flag $flag),)* usize,
      ) -> usize;

      static $original: Original<$kind> = Original::new();

      unsafe extern "C" fn $detour(
         message: usize,
         index: usize,
         item: *const u8,
         wide: f32,
         tall: f32,
         scale: f32,
         a: usize,
         b: u8,
         c: u8,
         d: u8,
         e: u8,
         f: u8,
         asked: u8,
         g: usize,
         h: usize,
         $($flag: u8,)*
         place: usize,
      ) -> usize {
         let plays = plays(item, asked);
         let _drawing = Drawing::begin(Drawn {
            item,
            index,
            size: [wide, tall],
            place: std::ptr::with_exposed_provenance(place),
         });
         unsafe {
            $original.function()(
               message, index, item, wide, tall, scale, a, b, c, d, e, f, plays, g, h,
               $($flag,)* place,
            )
         }
      }
   };
}

drawing!(DrawCall, DRAW, drawn, i);
drawing!(LongDrawFn, LONG_DRAW, long_drawn, i, j);

#[cfg(test)]
mod tests {
   use super::*;

   fn drawn(index: usize) -> Drawn {
      Drawn {
         item: std::ptr::null(),
         index,
         size: [1.0, 2.0],
         place: std::ptr::null(),
      }
   }

   #[test]
   fn a_picture_inside_another_gives_the_place_back() {
      let index = || DRAWN.get().map(|drawn| drawn.index);
      assert_eq!(index(), None);
      let outer = Drawing::begin(drawn(1));
      let inner = Drawing::begin(drawn(2));
      assert_eq!(index(), Some(2));
      drop(inner);
      assert_eq!(index(), Some(1));
      drop(outer);
      assert_eq!(index(), None);
   }
}
