use std::{
   cell::Cell,
   ptr,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::favorite_media::{
   FavoriteMedia,
   StarOnVideo,
   VIDEO_BOX_SPACE,
};

use super::{
   found_and_on,
   media::{
      Favorite,
      NONE,
      http_text,
      pixels,
   },
   star::star,
};
use crate::{
   detour::{
      Original,
      function_at,
   },
   gpui::{
      RawElement,
      Scratch,
   },
   host::nth_word,
};

type DrawCall = unsafe extern "C" fn(*mut u8, *mut u8, usize, usize) -> *mut u8;
type FinishCall = unsafe extern "C" fn(*mut u8, *mut u8) -> *mut u8;
type AddCall =
   unsafe extern "C" fn(longer: *mut u8, root: *mut u8, child: *mut RawElement) -> *mut u8;

static DRAW: Original<DrawCall> = Original::new();
static FINISH: Original<FinishCall> = Original::new();

thread_local! {
   static DRAWN: Cell<Option<(*const u8, usize)>> = const { Cell::new(None) };
}

pub unsafe fn install(image: &Image<'static>, found: &FavoriteMedia) {
   let Some(video) = &found.video else {
      return log::info!("favorite media: videos get no star on this build");
   };
   let is_hooked = unsafe {
      FINISH.at_call(image, video.finish, finished, "end of a favorite video")
         && DRAW.at_builder(
            image,
            video.draw,
            video_drawn,
            "drawing of a favorite video",
         )
   };
   if is_hooked {
      log::info!("star on videos: ready");
   }
}

unsafe extern "C" fn video_drawn(
   out: *mut u8,
   component: *mut u8,
   window: usize,
   app: usize,
) -> *mut u8 {
   let outer = DRAWN.replace(Some((component, app)));
   let drawn = unsafe { DRAW.function()(out, component, window, app) };
   DRAWN.set(outer);
   drawn
}

unsafe extern "C" fn finished(out: *mut u8, root: *mut u8) -> *mut u8 {
   if let Some(found) = found_and_on()
      && let Some(video) = &found.video
      && let Some((component, app)) = DRAWN.get().filter(|(component, _)| !component.is_null())
      && let Some(star) = unsafe { star_on(component, app, found, video) }
   {
      unsafe { add(root, star, video) };
   }
   unsafe { FINISH.function()(out, root) }
}

unsafe fn star_on(
   component: *const u8,
   app: usize,
   found: &FavoriteMedia,
   video: &StarOnVideo,
) -> Option<RawElement> {
   unsafe {
      let place = component.add(video.place.at);
      if place.cast::<u32>().read_unaligned() == video.place.nowhere {
         return None;
      }
      let id = nth_word(component, video.id);
      if nth_word(component, video.favorite) != NONE {
         return star(place, component.add(video.favorite), id, app, found);
      }
      let src = http_text(component.add(video.src))?;
      let size = component.add(video.size).cast::<[f32; 2]>();
      let favorite = Favorite::of(src, size.read_unaligned().map(pixels), true);
      star(place, favorite.lent(&found.gif).as_ptr(), id, app, found)
   }
}

unsafe fn add(root: *mut u8, mut star: RawElement, video: &StarOnVideo) {
   let mut longer = Scratch::<VIDEO_BOX_SPACE>::zeroed();
   unsafe {
      function_at::<AddCall>(video.add)(longer.as_mut_ptr(), root, &raw mut star);
      ptr::copy_nonoverlapping(longer.as_ptr(), root, video.div_bytes);
   }
}
