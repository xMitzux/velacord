use std::ffi::c_void;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::favorite_media::{
   FavoriteMedia,
   POSTER_CONTEXT_SPACE,
   POSTER_SPACE,
   StarOnPoster,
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
      RcParts,
      Scratch,
   },
   host::nth_word,
};

type CoverCall = unsafe extern "C" fn(node: usize, a: usize, b: usize) -> usize;
type CopyCall = unsafe extern "C" fn(copy: *mut u8, place: *const u8) -> *mut u8;
type DropCall = unsafe extern "C" fn(place: *mut u8);
type NewCall = unsafe extern "C" fn() -> usize;
type ComponentCall = unsafe extern "C" fn(
   element: *mut u8,
   id: *const u8,
   id_length: usize,
   data: *mut RcParts,
   draw: *const ClosureTable,
   otherwise: usize,
) -> *mut u8;
type AddCall = unsafe extern "C" fn(node: usize, child: *mut u8) -> usize;

static COVER: Original<CoverCall> = Original::new();
static DRAW: ClosureTable = ClosureTable::owning::<Preview>(drawn as *const c_void);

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
   place:    Scratch<POSTER_CONTEXT_SPACE>,
}

impl Preview {
   unsafe fn of(media: Drawn, found: &FavoriteMedia, poster: &StarOnPoster) -> Option<Box<Self>> {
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
         if nth_word(item, found.item.favorite) == NONE {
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
      let copy = function_at::<CopyCall>(poster.place.copy);
      unsafe { copy(preview.place.as_mut_ptr(), place) };
      Some(preview)
   }

   unsafe fn laid_over(self: Box<Self>, node: usize, poster: &StarOnPoster) -> Option<usize> {
      let id = format!("velacord-star-{:x}", short(self.favorite.src()));
      let data = gpui::new_rc_box(self)?;
      let wrap = function_at::<ComponentCall>(poster.wrap);
      let blank = function_at::<NewCall>(poster.blank);
      let add = function_at::<AddCall>(poster.add);
      let mut element = Scratch::<POSTER_SPACE>::zeroed();
      let place = element.as_mut_ptr();
      unsafe {
         wrap(place, id.as_ptr(), id.len(), data, &raw const DRAW, blank());
         Some(add(node, place))
      }
   }

   unsafe fn star(&self, app: usize, found: &FavoriteMedia) -> Option<RawElement> {
      let favorite = self.favorite.lent(&found.gif);
      unsafe { star(self.place.as_ptr(), favorite.as_ptr(), self.id, app, found) }
   }
}

impl Drop for Preview {
   fn drop(&mut self) {
      if let Some(poster) = FOUND.get().and_then(|found| found.poster.as_ref()) {
         unsafe { function_at::<DropCall>(poster.place.free)(self.place.as_mut_ptr()) };
      }
   }
}

unsafe extern "C" fn covered(node: usize, a: usize, b: usize) -> usize {
   let node = unsafe { COVER.function()(node, a, b) };
   let starred = || {
      let found = found_and_on().filter(|_| gpui::located())?;
      let (media, poster) = DRAWN.get().zip(found.poster.as_ref())?;
      unsafe { Preview::of(media, found, poster)?.laid_over(node, poster) }
   };
   starred().unwrap_or(node)
}

unsafe extern "C" fn drawn(
   out: *mut RawElement,
   data: *const *const Preview,
   _window: usize,
   app: usize,
) -> *mut RawElement {
   let star = found_and_on().and_then(|found| unsafe { (**data).star(app, found) });
   if let Some(element) = star.or_else(|| gpui::box_as_any(gpui::bare_box()?)) {
      unsafe { out.write(element) };
   }
   out
}
