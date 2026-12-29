use std::ffi::c_void;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::favorite_media::{
   FavoriteMedia,
   POSTER_CONTEXT_CAP,
   POSTER_ELEMENT_CAP,
   PosterStar,
};

use super::{
   DRAWN,
   Drawn,
   FOUND,
   found_and_on,
   media::{
      Favorite,
      NONE,
      http_text,
      pixels,
      short,
      size_at,
   },
   star::star,
};
use crate::{
   detour::{
      Original,
      function_at,
   },
   gpui::{
      self,
      ClosureTable,
      RawElement,
      RcInner,
      Scratch,
   },
   host::word_at,
};

type CoverFn = unsafe extern "C" fn(node: usize, a: usize, b: usize) -> usize;
type CopyFn = unsafe extern "C" fn(copy: *mut u8, place: *const u8) -> *mut u8;
type DropFn = unsafe extern "C" fn(place: *mut u8);
type NewFn = unsafe extern "C" fn() -> usize;
type ComponentFn = unsafe extern "C" fn(
   element: *mut u8,
   id: *const u8,
   id_length: usize,
   data: *mut RcInner,
   draw: *const ClosureTable,
   otherwise: usize,
) -> *mut u8;
type AddFn = unsafe extern "C" fn(node: usize, child: *mut u8) -> usize;

static COVER: Original<CoverFn> = Original::new();
static DRAW: ClosureTable = ClosureTable {
   drop_in_place: forget as *const c_void,
   ..ClosureTable::for_u64(drawn as *const c_void)
};

pub unsafe fn install(image: &Image<'static>, found: &FavoriteMedia) {
   match &found.poster {
      Some(poster) => {
         unsafe { COVER.at_call(image, poster.cover, covered, "favorite poster") };
      },
      None => log::info!("favorite media: video previews get no star on this build"),
   }
}

struct Preview {
   id:       usize,
   favorite: Favorite<'static>,
   place:    Scratch<POSTER_CONTEXT_CAP>,
}

impl Preview {
   unsafe fn of(media: Drawn, found: &FavoriteMedia, poster: &PosterStar) -> Option<Box<Self>> {
      let Drawn {
         item,
         index,
         size: [wide, tall],
         place,
      } = media;
      if item.is_null() || place.is_null() {
         return None;
      }
      let favorite = unsafe {
         if place.cast::<u32>().read_unaligned() == found.video.as_ref()?.place.nowhere {
            return None;
         }
         if word_at(item, found.item.favorite) == NONE {
            let [stored_wide, stored_tall] = found.item.size.map(|field| size_at(item.add(field)));
            let size = [
               stored_wide.unwrap_or_else(|| pixels(wide)),
               stored_tall.unwrap_or_else(|| pixels(tall)),
            ];
            Favorite::of(http_text(item.add(found.item.url))?, size, true)
         } else {
            Favorite::read(item.add(found.item.favorite), &found.gif)?
         }
      };
      let mut preview = Box::new(Self {
         id:       index,
         favorite: favorite.as_video(),
         place:    Scratch::zeroed(),
      });
      let copy = function_at::<CopyFn>(poster.place.copy);
      unsafe { copy(preview.place.as_mut_ptr(), place) };
      Some(preview)
   }
}

impl Drop for Preview {
   fn drop(&mut self) {
      if let Some(poster) = FOUND.get().and_then(|found| found.poster.as_ref()) {
         unsafe { function_at::<DropFn>(poster.place.free)(self.place.as_mut_ptr()) };
      }
   }
}

unsafe extern "C" fn covered(node: usize, a: usize, b: usize) -> usize {
   let node = unsafe { COVER.function()(node, a, b) };
   let Some(found) = found_and_on().filter(|_| gpui::located()) else {
      return node;
   };
   DRAWN
      .get()
      .and_then(|media| unsafe { with_star(node, media, found) })
      .unwrap_or(node)
}

unsafe fn with_star(node: usize, media: Drawn, found: &FavoriteMedia) -> Option<usize> {
   let poster = found.poster.as_ref()?;
   let preview = unsafe { Preview::of(media, found, poster) }?;
   let id = format!("velacord-star-{:x}", short(preview.favorite.src()));
   let data = gpui::alloc_rc_box(preview)?;
   let mut element = Scratch::<POSTER_ELEMENT_CAP>::zeroed();
   unsafe {
      function_at::<ComponentFn>(poster.wrap)(
         element.as_mut_ptr(),
         id.as_ptr(),
         id.len(),
         data,
         &raw const DRAW,
         function_at::<NewFn>(poster.blank)(),
      );
      let add = function_at::<AddFn>(poster.add);
      Some(add(node, element.as_mut_ptr()))
   }
}

unsafe extern "C" fn forget(data: *mut *mut Preview) {
   drop(unsafe { Box::from_raw(data.read()) });
}

unsafe extern "C" fn drawn(
   out: *mut RawElement,
   data: *const *const Preview,
   _window: usize,
   app: usize,
) -> *mut RawElement {
   let preview = unsafe { &*data.read() };
   let star = found_and_on().and_then(|found| {
      let favorite = preview.favorite.lent(&found.gif);
      let place = preview.place.as_ptr();
      unsafe { star(place, favorite.as_ptr(), preview.id, app, found) }
   });
   if let Some(element) = star.or_else(|| gpui::div_any(gpui::raw_div()?)) {
      unsafe { out.write(element) };
   }
   out
}
