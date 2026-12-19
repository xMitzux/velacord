use std::{
   borrow::Cow,
   cell::Cell,
   collections::HashSet,
   ffi::c_void,
   hash::{
      DefaultHasher,
      Hash,
      Hasher,
   },
   mem::MaybeUninit,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::favorite_media::{
   FavoriteMedia,
   GIF_CAP,
   GifLayout,
   POSTER_CONTEXT_CAP,
   POSTER_ELEMENT_CAP,
   PosterStar,
   VIDEO_DIV_CAP,
};

use crate::gpui::{
   self,
   RawAnyElement,
   RcFnVtbl,
   Scratch,
};

type BuildFn = unsafe extern "C" fn(*mut u8, usize, usize, usize, usize) -> *mut u8;
type StringFn = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
type AccessoryFn =
   unsafe extern "C" fn(*mut u8, usize, *const u8, usize, u8, u8, u8, usize) -> *mut u8;
type AnimatedFn = unsafe extern "C" fn(*const u8, usize, *const u8, usize, u8) -> bool;
type RenderFn = unsafe extern "C" fn(
   usize,
   usize,
   *const u8,
   f32,
   f32,
   f32,
   usize,
   u8,
   u8,
   u8,
   u8,
   u8,
   u8,
   usize,
   usize,
   u8,
   usize,
) -> usize;
type RenderExtraFn = unsafe extern "C" fn(
   usize,
   usize,
   *const u8,
   f32,
   f32,
   f32,
   usize,
   u8,
   u8,
   u8,
   u8,
   u8,
   u8,
   usize,
   usize,
   u8,
   u8,
   usize,
) -> usize;
type ClickFn = unsafe extern "C" fn(usize, u8, *const usize) -> usize;
type CapturedClickFn = unsafe extern "C" fn(usize, *const usize) -> usize;
type VideoRenderFn = unsafe extern "C" fn(*mut u8, *mut u8, usize, usize) -> *mut u8;
type FinishFn = unsafe extern "C" fn(*mut u8, *mut u8) -> *mut u8;
type ChildrenFn = unsafe extern "C" fn(*mut u8, *mut u8, *mut u8) -> *mut u8;
type CoverFn = unsafe extern "C" fn(usize, usize, usize) -> usize;
type ComponentFn = unsafe extern "C" fn(
   *mut u8,
   *const u8,
   usize,
   *mut gpui::RcInner,
   *const RcFnVtbl,
   usize,
) -> *mut u8;
type PushFn = unsafe extern "C" fn(usize, *mut u8) -> usize;
type CloneFn = unsafe extern "C" fn(*mut u8, *const u8) -> *mut u8;

static ORIGINAL: OnceLock<BuildFn> = OnceLock::new();
static ACCESSORY: OnceLock<AccessoryFn> = OnceLock::new();
static ANIMATED: OnceLock<AnimatedFn> = OnceLock::new();
static RENDER: OnceLock<RenderFn> = OnceLock::new();
static RENDER_EXTRA: OnceLock<RenderExtraFn> = OnceLock::new();
static CLICK: OnceLock<ClickFn> = OnceLock::new();
static CAPTURED_CLICK: OnceLock<CapturedClickFn> = OnceLock::new();
static VIDEO_RENDER: OnceLock<VideoRenderFn> = OnceLock::new();
static FINISH: OnceLock<FinishFn> = OnceLock::new();
static COVER: OnceLock<CoverFn> = OnceLock::new();
static FOUND: OnceLock<FavoriteMedia> = OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(false);
static BROKEN: AtomicBool = AtomicBool::new(false);

static PROMOTED: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(Mutex::default);
const MAX_PROMOTED: usize = 4096;
const POSITION_ABSOLUTE: u8 = 1;

static STAR_VTABLE: RcFnVtbl = RcFnVtbl {
   drop_in_place: drop_star as *const c_void,
   ..RcFnVtbl::for_u64(call_star as *const c_void)
};

#[derive(Clone, Copy)]
struct Media {
   id:      usize,
   item:    *const u8,
   context: *const u8,
   width:   f32,
   height:  f32,
}

thread_local! {
   static RENDERING_MEDIA: Cell<Option<Media>> = const { Cell::new(None) };
   static RENDERING_VIDEO: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::FAVORITE_MEDIA.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("favorite media: {err}");
         return;
      },
   };
   let _ = FOUND.set(found);
   if found.render_extra {
      if let Some(orig) = unsafe {
         crate::hook_sret(
            image,
            found.render,
            render_extra as *const () as usize,
            "favorite media render",
         )
      } {
         let _ = RENDER_EXTRA.set(orig);
      }
   } else if let Some(orig) = unsafe {
      crate::hook_sret(
         image,
         found.render,
         render as *const () as usize,
         "favorite media render",
      )
   } {
      let _ = RENDER.set(orig);
   }
   install_click(image, &found);
   install_video(image, &found);
   install_poster(image, &found);
   if let Some(orig) = unsafe {
      crate::hook_sret(
         image,
         found.build,
         build as *const () as usize,
         "favorite media",
      )
   } {
      let _ = ORIGINAL.set(orig);
   }
   for site in [found.animated_call, found.embed_animated_call] {
      if let Some(orig) = unsafe {
         crate::hook_call(
            image,
            site,
            animated as *const () as usize,
            "favorite media animated",
         )
      } {
         let _ = ANIMATED.set(orig);
      }
   }
   if let Some(orig) = unsafe {
      crate::hook_sret(
         image,
         found.accessory,
         accessory as *const () as usize,
         "favorite media accessory",
      )
   } {
      let _ = ACCESSORY.set(orig);
   }
   if ready() {
      log::info!("favorite media: native star hooks installed");
   }
}

fn install_click(image: &Image<'static>, found: &FavoriteMedia) {
   const WHAT: &str = "favorite media click";
   if found.click_item.is_some() {
      let detour = captured_click as *const () as usize;
      if let Some(orig) = unsafe { crate::hook_sret(image, found.clickable, detour, WHAT) } {
         let _ = CAPTURED_CLICK.set(orig);
      }
   } else {
      let detour = clickable as *const () as usize;
      if let Some(orig) = unsafe { crate::hook_sret(image, found.clickable, detour, WHAT) } {
         let _ = CLICK.set(orig);
      }
   }
}

fn install_video(image: &Image<'static>, found: &FavoriteMedia) {
   let Some(video) = &found.video else {
      log::warn!("favorite video: not located on this build, videos get no star");
      return;
   };
   let Some(orig) = (unsafe {
      crate::hook_call(
         image,
         video.finish,
         finish as *const () as usize,
         "favorite video finish",
      )
   }) else {
      return;
   };
   let _ = FINISH.set(orig);
   if let Some(orig) = unsafe {
      crate::hook_sret(
         image,
         video.render,
         video_render as *const () as usize,
         "favorite video render",
      )
   } {
      let _ = VIDEO_RENDER.set(orig);
      log::info!("favorite media: video star hooks installed");
   }
}

fn install_poster(image: &Image<'static>, found: &FavoriteMedia) {
   let Some(poster) = &found.poster else {
      log::warn!("favorite poster: not located on this build, posters get no star");
      return;
   };
   if let Some(orig) = unsafe {
      crate::hook_call(
         image,
         poster.cover,
         cover as *const () as usize,
         "favorite poster",
      )
   } {
      let _ = COVER.set(orig);
   }
}

pub fn ready() -> bool {
   ORIGINAL.get().is_some()
      && ANIMATED.get().is_some()
      && ACCESSORY.get().is_some()
      && (RENDER.get().is_some() || RENDER_EXTRA.get().is_some())
      && (CLICK.get().is_some() || CAPTURED_CLICK.get().is_some())
}

pub fn enable(on: bool) {
   ENABLED.store(on, Ordering::Release);
}

struct Favorite<'a> {
   key:    Cow<'a, [u8]>,
   src:    Cow<'a, [u8]>,
   width:  u32,
   height: u32,
   video:  bool,
}

impl<'a> Favorite<'a> {
   fn of_src(src: &'a [u8], width: u32, height: u32, video: bool) -> Self {
      const PROXY: &[u8] = b"https://media.discordapp.net/attachments/";
      const CDN: &[u8] = b"https://cdn.discordapp.com/attachments/";
      let key = src
         .strip_prefix(PROXY)
         .map_or(Cow::Borrowed(src), |rest| Cow::Owned([CDN, rest].concat()));
      Self {
         key,
         src: Cow::Borrowed(src),
         width,
         height,
         video,
      }
   }

   unsafe fn read(at: *const u8, layout: &GifLayout) -> Option<Self> {
      unsafe {
         Some(Self {
            key:    Cow::Borrowed(http_string(at.add(layout.url))?),
            src:    Cow::Borrowed(http_string(at.add(layout.src))?),
            width:  at.add(layout.width).cast::<u32>().read_unaligned(),
            height: at.add(layout.height).cast::<u32>().read_unaligned(),
            video:  at.add(layout.video).read() != 0,
         })
      }
   }

   fn into_owned(self) -> Favorite<'static> {
      Favorite {
         key:    Cow::Owned(self.key.into_owned()),
         src:    Cow::Owned(self.src.into_owned()),
         width:  self.width,
         height: self.height,
         video:  self.video,
      }
   }

   fn borrowed(&self, layout: &GifLayout) -> Scratch<GIF_CAP> {
      let mut out = Scratch::zeroed();
      let strings = [
         (Some(layout.url), &self.key),
         (Some(layout.src), &self.src),
         (layout.gif_src, &self.src),
      ];
      for (at, string) in strings {
         if let Some(at) = at {
            out.put(at, [string.len(), string.as_ptr() as usize, string.len()]);
         }
      }
      out.put(layout.width, self.width);
      out.put(layout.height, self.height);
      out.put(layout.video, u8::from(self.video));
      out
   }

   unsafe fn write(&self, at: *mut u8, layout: &GifLayout, clone: Option<StringFn>) {
      let texts = [
         (Some(layout.url), &self.key),
         (Some(layout.src), &self.src),
         (layout.gif_src, &self.src),
      ];
      let mut owned = [[0; 3]; 3];
      for ((field, text), owned) in texts.iter().zip(&mut owned) {
         if field.is_some() {
            let Some(copy) = (unsafe { own(text, clone) }) else {
               return;
            };
            *owned = copy;
         }
      }
      unsafe {
         at.write_bytes(0, layout.size);
         for ((field, _), owned) in texts.iter().zip(owned) {
            if let Some(field) = field {
               at.add(*field).cast::<[usize; 3]>().write_unaligned(owned);
            }
         }
         at.add(layout.width)
            .cast::<u32>()
            .write_unaligned(self.width);
         at.add(layout.height)
            .cast::<u32>()
            .write_unaligned(self.height);
         at.add(layout.video).write(u8::from(self.video));
      }
   }
}

unsafe fn own(text: &[u8], clone: Option<StringFn>) -> Option<[usize; 3]> {
   if let Some(clone) = clone {
      let mut out = MaybeUninit::<[usize; 3]>::uninit();
      return Some(unsafe {
         clone(out.as_mut_ptr().cast(), text.as_ptr(), text.len());
         out.assume_init()
      });
   }
   let copy = gpui::host_alloc(text.len().max(1), 1).filter(|copy| !copy.is_null())?;
   unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), copy, text.len()) };
   Some([text.len().max(1), copy as usize, text.len()])
}

fn key(url: &[u8]) -> u64 {
   let mut hasher = DefaultHasher::new();
   url.hash(&mut hasher);
   hasher.finish()
}

fn promote(url: &[u8]) {
   let mut set = PROMOTED.lock().unwrap_or_else(PoisonError::into_inner);
   if set.len() >= MAX_PROMOTED {
      set.clear();
   }
   set.insert(key(url));
}

fn is_promoted(url: &[u8]) -> bool {
   PROMOTED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .contains(&key(url))
}

fn promoted_image(item: *const u8, found: &FavoriteMedia) -> bool {
   !item.is_null()
      && unsafe {
         item.add(found.kind).read() == found.image_kind
            && http_string(item.add(found.url)).is_some_and(is_promoted)
      }
}

extern "C" fn animated(
   url: *const u8,
   url_len: usize,
   proxy: *const u8,
   proxy_len: usize,
   flagged: u8,
) -> bool {
   let original = unsafe { ANIMATED.wait()(url, url_len, proxy, proxy_len, flagged) };
   if original || !ENABLED.load(Ordering::Acquire) {
      return original;
   }
   let (url, len) = if url_len == 0 {
      (proxy, proxy_len)
   } else {
      (url, url_len)
   };
   if url.is_null() || len > 64 * 1024 {
      return false;
   }
   still_image(unsafe { std::slice::from_raw_parts(url, len) })
}

fn still_image(url: &[u8]) -> bool {
   const STILLS: [&[u8]; 10] = [
      b"png", b"jpg", b"jpeg", b"jfif", b"webp", b"bmp", b"tif", b"tiff", b"heic", b"heif",
   ];
   let path = url
      .split(|&b| b == b'?' || b == b'#')
      .next()
      .unwrap_or_default();
   path.iter().rposition(|&b| b == b'.').is_some_and(|dot| {
      STILLS
         .iter()
         .any(|still| path[dot + 1..].eq_ignore_ascii_case(still))
   })
}

extern "C" fn accessory(
   out: *mut u8,
   window: usize,
   favorite: *const u8,
   id: usize,
   format: u8,
   allowed: u8,
   selected: u8,
   context: usize,
) -> *mut u8 {
   let enabled = ENABLED.load(Ordering::Acquire) && !favorite.is_null();
   let found = FOUND.get();
   if enabled && allowed == 0 && selected == 0 && found.is_some_and(|found| ours(favorite, found)) {
      unsafe { out.cast::<u64>().write_unaligned(0) };
      return out;
   }
   let format = match found {
      Some(found) if enabled => found.gif_format,
      _ => format,
   };
   unsafe {
      ACCESSORY.wait()(
         out, window, favorite, id, format, allowed, selected, context,
      )
   }
}

fn ours(favorite: *const u8, found: &FavoriteMedia) -> bool {
   unsafe { http_string(favorite.add(found.gif.src)) }.is_some_and(is_promoted)
}

extern "C" fn build(
   out: *mut u8,
   context: usize,
   message: usize,
   options: usize,
   extra: usize,
) -> *mut u8 {
   let result = unsafe { ORIGINAL.wait()(out, context, message, options, extra) };
   if ENABLED.load(Ordering::Acquire)
      && !result.is_null()
      && let Some(found) = FOUND.get()
   {
      unsafe { populate(result, found) };
   }
   result
}

unsafe fn populate(vector: *mut u8, found: &FavoriteMedia) {
   let Some((items, len)) = (unsafe { raw_slice(vector, 1024) }) else {
      return;
   };
   let clone = found
      .string_from_slice
      .map(|clone| unsafe { std::mem::transmute::<usize, StringFn>(clone) });
   for index in 0..len {
      unsafe { populate_item(items.add(index * found.item_size), found, clone) };
   }
}

unsafe fn populate_item(item: *mut u8, found: &FavoriteMedia, clone: Option<StringFn>) {
   let (favorite, promoted, width, height) = unsafe {
      (
         item.add(found.favorite),
         item.add(found.kind).read() == found.image_kind
            && item.add(found.animation).cast::<usize>().read_unaligned() != usize::MAX,
         dimension(item.add(found.width)),
         dimension(item.add(found.height)),
      )
   };
   if !promoted || unsafe { favorite.cast::<usize>().read_unaligned() } != usize::MAX {
      return;
   }
   let (Some(width), Some(height)) = (width, height) else {
      return;
   };
   let Some(url) = (unsafe { http_string(item.add(found.url)) }) else {
      return;
   };
   promote(url);
   unsafe {
      Favorite::of_src(url, width, height, false).write(favorite, &found.gif, clone);
   }
}

unsafe fn dimension(field: *const u8) -> Option<u32> {
   unsafe {
      if field.cast::<u32>().read_unaligned() != 1 {
         return None;
      }
      let value = field.add(4).cast::<u32>().read_unaligned();
      (value > 0).then_some(value)
   }
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to a positive pixel size first"
)]
const fn pixels(value: f32) -> u32 {
   value.clamp(1.0, 16384.0).round() as u32
}

unsafe fn raw_slice(at: *const u8, max: usize) -> Option<(*mut u8, usize)> {
   let (capacity, ptr, len) = unsafe {
      (
         at.cast::<usize>().read_unaligned(),
         at.add(8).cast::<*mut u8>().read_unaligned(),
         at.add(16).cast::<usize>().read_unaligned(),
      )
   };
   (!ptr.is_null() && len <= capacity && len <= max).then_some((ptr, len))
}

unsafe fn http_string<'a>(field: *const u8) -> Option<&'a [u8]> {
   let (ptr, len) = unsafe { raw_slice(field, 64 * 1024) }.filter(|&(_, len)| len != 0)?;
   let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
   (bytes.starts_with(b"https://") || bytes.starts_with(b"http://")).then_some(bytes)
}

extern "C" fn clickable(builder: usize, clickable: u8, captures: *const usize) -> usize {
   let clickable = if clickable == 0
      && !captures.is_null()
      && ENABLED.load(Ordering::Acquire)
      && FOUND
         .get()
         .is_some_and(|found| promoted_image(unsafe { captures.add(1).read() } as *const u8, found))
   {
      1
   } else {
      clickable
   };
   unsafe { CLICK.wait()(builder, clickable, captures) }
}

extern "C" fn captured_click(builder: usize, captures: *const usize) -> usize {
   if !captures.is_null()
      && ENABLED.load(Ordering::Acquire)
      && let Some(found) = FOUND.get()
      && let Some(item) = found.click_item
   {
      unsafe {
         let flag = captures.read() as *mut u8;
         let item = captures.byte_add(item).read() as *const u8;
         if !flag.is_null() && flag.read() == 0 && promoted_image(item, found) {
            flag.write(1);
         }
      }
   }
   unsafe { CAPTURED_CLICK.wait()(builder, captures) }
}

extern "C" fn render(
   message: usize,
   index: usize,
   item: *const u8,
   width: f32,
   height: f32,
   scale: f32,
   a7: usize,
   a8: u8,
   a9: u8,
   a10: u8,
   a11: u8,
   a12: u8,
   play: u8,
   a14: usize,
   a15: usize,
   a16: u8,
   context: usize,
) -> usize {
   let (play, outer) = enter_render(index, item, width, height, play, context);
   let result = unsafe {
      RENDER.wait()(
         message, index, item, width, height, scale, a7, a8, a9, a10, a11, a12, play, a14, a15,
         a16, context,
      )
   };
   RENDERING_MEDIA.set(outer);
   result
}

extern "C" fn render_extra(
   message: usize,
   index: usize,
   item: *const u8,
   width: f32,
   height: f32,
   scale: f32,
   a7: usize,
   a8: u8,
   a9: u8,
   a10: u8,
   a11: u8,
   a12: u8,
   play: u8,
   a14: usize,
   a15: usize,
   a16: u8,
   a17: u8,
   context: usize,
) -> usize {
   let (play, outer) = enter_render(index, item, width, height, play, context);
   let result = unsafe {
      RENDER_EXTRA.wait()(
         message, index, item, width, height, scale, a7, a8, a9, a10, a11, a12, play, a14, a15,
         a16, a17, context,
      )
   };
   RENDERING_MEDIA.set(outer);
   result
}

fn enter_render(
   index: usize,
   item: *const u8,
   width: f32,
   height: f32,
   play: u8,
   context: usize,
) -> (u8, Option<Media>) {
   let play = if play == 0
      && !item.is_null()
      && ENABLED.load(Ordering::Acquire)
      && FOUND.get().is_some_and(|found| promoted_image(item, found))
   {
      1
   } else {
      play
   };
   let media = Media {
      id: index,
      item,
      context: context as *const u8,
      width,
      height,
   };
   (play, RENDERING_MEDIA.replace(Some(media)))
}

unsafe fn star_layer(
   context: *const u8,
   metadata: *const u8,
   id: usize,
   app: usize,
   found: &FavoriteMedia,
) -> Option<RawAnyElement> {
   if BROKEN.load(Ordering::Relaxed) || !gpui::supports_hover_style() || !gpui::supports_push_any()
   {
      return None;
   }
   let mut star = MaybeUninit::<RawAnyElement>::zeroed();
   let mut star = unsafe {
      std::mem::transmute::<usize, AccessoryFn>(found.accessory)(
         star.as_mut_ptr().cast(),
         context as usize,
         metadata,
         id,
         found.gif_format,
         1,
         1,
         app,
      );
      if star.as_ptr().cast::<u64>().read() == 0 {
         return None;
      }
      star.assume_init()
   };
   let mut layer = gpui::raw_div()?;
   gpui::style_div(&mut layer, |s| {
      s.set(s.at.position, POSITION_ABSOLUTE);
      s.lengths(&s.at.inset, gpui::gpui_px(0.0));
      s.float(s.at.opacity, 0.0);
   });
   let shown = |s: &gpui::Style| s.float(s.at.opacity, 1.0);
   if !gpui::hover_style(&mut layer, "velacord-video-star", shown)
      || !gpui::push_any(&mut layer, &mut star)
   {
      BROKEN.store(true, Ordering::Relaxed);
      log::warn!("favorite video: no native hover style");
      return None;
   }
   gpui::div_any(layer)
}

extern "C" fn video_render(out: *mut u8, component: *mut u8, window: usize, app: usize) -> *mut u8 {
   let outer = RENDERING_VIDEO.replace((component as usize, app));
   let result = unsafe { VIDEO_RENDER.wait()(out, component, window, app) };
   RENDERING_VIDEO.set(outer);
   result
}

extern "C" fn finish(out: *mut u8, root: *mut u8) -> *mut u8 {
   let (component, app) = RENDERING_VIDEO.get();
   if ENABLED.load(Ordering::Acquire)
      && component != 0
      && let Some(found) = FOUND.get()
   {
      unsafe { add_video_star(root, component as *const u8, app, found) };
   }
   unsafe { FINISH.wait()(out, root) }
}

unsafe fn add_video_star(root: *mut u8, component: *const u8, app: usize, found: &FavoriteMedia) {
   let Some(video) = &found.video else {
      return;
   };
   let (context, favorite, id) = unsafe {
      let context = component.add(video.context);
      if context.cast::<u32>().read_unaligned() == video.no_accessory {
         return;
      }
      (
         context,
         component.add(video.favorite),
         component.add(video.id).cast::<usize>().read_unaligned(),
      )
   };
   let star = if unsafe { favorite.cast::<usize>().read_unaligned() } == usize::MAX {
      let Some(src) = (unsafe { http_string(component.add(video.src)) }) else {
         return;
      };
      let [width, height] = [0, 4].map(|at| {
         pixels(unsafe {
            component
               .add(video.size + at)
               .cast::<f32>()
               .read_unaligned()
         })
      });
      let metadata = Favorite::of_src(src, width, height, true).borrowed(&found.gif);
      unsafe { star_layer(context, metadata.as_ptr(), id, app, found) }
   } else {
      unsafe { star_layer(context, favorite, id, app, found) }
   };
   let Some(mut layer) = star else {
      return;
   };
   let mut moved = Scratch::<VIDEO_DIV_CAP>::zeroed();
   unsafe {
      std::mem::transmute::<usize, ChildrenFn>(video.children)(
         moved.as_mut_ptr(),
         root,
         (&raw mut layer).cast(),
      );
      std::ptr::copy_nonoverlapping(moved.as_ptr(), root, video.div_size);
   }
}

struct Star {
   context:  Scratch<POSTER_CONTEXT_CAP>,
   favorite: Favorite<'static>,
   id:       usize,
}

impl Drop for Star {
   fn drop(&mut self) {
      if let Some(poster) = FOUND.get().and_then(|found| found.poster.as_ref()) {
         unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(*mut u8)>(poster.context_drop)(
               self.context.as_mut_ptr(),
            );
         }
      }
   }
}

impl Star {
   unsafe fn new(media: Media, found: &FavoriteMedia, poster: &PosterStar) -> Option<Box<Self>> {
      let item = media.item;
      if item.is_null() || media.context.is_null() {
         return None;
      }
      if unsafe { media.context.cast::<u32>().read_unaligned() }
         == found.video.as_ref()?.no_accessory
      {
         return None;
      }
      let favorite = unsafe {
         let favorite = item.add(found.favorite);
         if favorite.cast::<usize>().read_unaligned() == usize::MAX {
            let size = |field: usize, fallback: f32| {
               dimension(item.add(field)).unwrap_or_else(|| pixels(fallback))
            };
            Favorite::of_src(
               http_string(item.add(found.url))?,
               size(found.width, media.width),
               size(found.height, media.height),
               true,
            )
         } else {
            Favorite {
               video: true,
               ..Favorite::read(favorite, &found.gif)?
            }
         }
      };
      let mut star = Box::new(Self {
         context:  Scratch::zeroed(),
         favorite: favorite.into_owned(),
         id:       media.id,
      });
      unsafe {
         std::mem::transmute::<usize, CloneFn>(poster.context_clone)(
            star.context.as_mut_ptr(),
            media.context,
         );
      }
      Some(star)
   }
}

extern "C" fn cover(node: usize, a: usize, b: usize) -> usize {
   let node = unsafe { COVER.wait()(node, a, b) };
   if !ENABLED.load(Ordering::Acquire) || !gpui::located() {
      return node;
   }
   let (Some(media), Some(found)) = (RENDERING_MEDIA.get(), FOUND.get()) else {
      return node;
   };
   unsafe { add_poster_star(node, media, found) }.unwrap_or(node)
}

unsafe fn add_poster_star(node: usize, media: Media, found: &FavoriteMedia) -> Option<usize> {
   let poster = found.poster.as_ref()?;
   let star = unsafe { Star::new(media, found, poster) }?;
   let key = format!("velacord-star-{:x}", key(&star.favorite.src));
   let rc = gpui::alloc_rc_u64(Box::into_raw(star) as u64)?;
   let mut element = Scratch::<POSTER_ELEMENT_CAP>::zeroed();
   unsafe {
      let fallback =
         std::mem::transmute::<usize, unsafe extern "C" fn() -> usize>(poster.node_new)();
      std::mem::transmute::<usize, ComponentFn>(poster.component)(
         element.as_mut_ptr(),
         key.as_ptr(),
         key.len(),
         rc,
         &raw const STAR_VTABLE,
         fallback,
      );
      Some(std::mem::transmute::<usize, PushFn>(poster.push)(
         node,
         element.as_mut_ptr(),
      ))
   }
}

unsafe extern "C" fn drop_star(data: *mut *mut Star) {
   drop(unsafe { Box::from_raw(data.read()) });
}

unsafe extern "C" fn call_star(
   out: *mut RawAnyElement,
   data: *const *mut Star,
   _window: usize,
   app: usize,
) -> *mut RawAnyElement {
   let star = unsafe { &*data.read() };
   let element = if ENABLED.load(Ordering::Acquire)
      && let Some(found) = FOUND.get()
   {
      let metadata = star.favorite.borrowed(&found.gif);
      unsafe {
         star_layer(
            star.context.as_ptr(),
            metadata.as_ptr(),
            star.id,
            app,
            found,
         )
      }
   } else {
      None
   };
   if let Some(element) = element.or_else(|| gpui::div_any(gpui::raw_div()?)) {
      unsafe { out.write(element) };
   }
   out
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::locate::favorite_media::GifLayout;

   use super::{
      Favorite,
      still_image,
   };

   #[test]
   fn only_still_image_paths_are_promoted() {
      assert!(still_image(
         b"https://cdn.discordapp.com/attachments/1/2/c.PNG?ex=1&hm=2"
      ));
      assert!(still_image(
         b"https://media.discordapp.net/attachments/1/2/photo.jpeg"
      ));
      assert!(!still_image(
         b"https://cdn.discordapp.com/attachments/1/2/c.gif?x=.png"
      ));
      assert!(!still_image(
         b"https://cdn.discordapp.com/attachments/1/2/clip.mp4"
      ));
      assert!(!still_image(
         b"https://cdn.discordapp.com/attachments/1/2/noext"
      ));
   }

   #[test]
   fn attachment_favorites_use_the_cdn_url() {
      let proxied = b"https://media.discordapp.net/attachments/1/2/a.mp4?ex=1";
      assert_eq!(
         &*Favorite::of_src(proxied, 1, 1, true).key,
         b"https://cdn.discordapp.com/attachments/1/2/a.mp4?ex=1"
      );
      let external = b"https://images-ext-1.discordapp.net/external/x/a.png";
      assert_eq!(&*Favorite::of_src(external, 1, 1, false).key, external);
   }

   #[test]
   fn borrowed_metadata_reads_back() {
      let layout = GifLayout {
         url:     0,
         src:     24,
         width:   48,
         height:  52,
         video:   56,
         size:    88,
         gif_src: Some(64),
      };
      let src = b"https://media.discordapp.net/attachments/1/2/a.png";
      let favorite = Favorite::of_src(src, 640, 480, true);
      let borrowed = favorite.borrowed(&layout);
      let read = unsafe { Favorite::read(borrowed.as_ptr(), &layout) }.unwrap();
      assert_eq!((&*read.key, &*read.src), (&*favorite.key, &src[..]));
      assert_eq!((read.width, read.height, read.video), (640, 480, true));
   }
}
