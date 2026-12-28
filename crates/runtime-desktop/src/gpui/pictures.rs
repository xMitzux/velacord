use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::OnceLock,
};

use phoenix_sigs::{
   layout,
   locate::{
      image::{
         ImgBuilders,
         img_builders,
      },
      svg::{
         SvgBuilders,
         svg_builders,
      },
   },
};

use super::{
   chrome::Hsla,
   raw::{
      RawAnyElement,
      Scratch,
      W_FULL,
      gpui_px,
   },
   style::{
      HIDDEN,
      Style,
   },
   toolkit::{
      Make1,
      Make2,
      Make3,
      Widget,
      located,
      toolkit,
   },
};
use crate::{
   detour::function_at,
   located::{
      LazyIndex,
      get,
   },
};

type RawSvg = Scratch<{ layout::SVG_CAP }>;
type RawImg = Scratch<{ layout::IMG_CAP }>;

static SVG: OnceLock<SvgBuilders> = OnceLock::new();
static IMG: OnceLock<ImgBuilders> = OnceLock::new();

thread_local! {
   static APP: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
}

pub fn locate_svg(ix: &LazyIndex<'_>) {
   let widget = Widget {
      name:     "Svg",
      without:  "icons fall back to text",
      size:     |found: &SvgBuilders| found.element.bytes,
      builders: |found| {
         let path = &mut found.path;
         found.element.calls().into_iter().chain([path]).collect()
      },
   };
   let found = get("svg::svg_builders", || svg_builders(ix));
   widget.keep(&SVG, found.map(Some));
}

pub fn locate_img(ix: &LazyIndex<'_>) {
   let Some(kit) = toolkit() else {
      return;
   };
   let widget = Widget {
      name:     "Img",
      without:  "images are not drawn",
      size:     |found: &ImgBuilders| found.element.bytes,
      builders: |found| found.element.calls().into(),
   };
   let interactivity = kit.layout.div.interactivity.bytes;
   let found = get("image::img_builders", || img_builders(ix, interactivity));
   widget.keep(&IMG, found.map(Some));
}

pub fn svg_ready() -> bool {
   SVG.get().is_some() && toolkit().is_some()
}

fn finished<const N: usize>(
   mut raw: Scratch<N>,
   style_box: usize,
   finish: usize,
   look: impl FnOnce(&Style),
) -> RawAnyElement {
   if let Some(style) = Style::over(raw.pointer(style_box)) {
      look(&style);
   }
   let finish: Make1<RawAnyElement, *mut Scratch<N>> = function_at(finish);
   RawAnyElement::built(|out| unsafe { finish(out, &raw mut raw) })
}

pub fn svg_any(path: &'static str, size: u64, color: Hsla) -> Option<RawAnyElement> {
   let (kit, found) = (toolkit()?, SVG.get()?);
   let new: Make1<RawSvg, *const c_void> = function_at(found.element.make);
   let set_path: Make3<RawSvg, *mut RawSvg, *const u8, usize> = function_at(found.path);
   let mut plain = RawSvg::built(|out| unsafe { new(out, kit.caller()) });
   let icon =
      RawSvg::built(|out| unsafe { set_path(out, &raw mut plain, path.as_ptr(), path.len()) });
   Some(finished(icon, found.style, found.element.finish, |s| {
      s.size([size; 2]);
      s.shrink(0.0);
      s.hsla(s.at.text.color, color);
   }))
}

pub fn with_app<T>(app: *mut c_void, build: impl FnOnce() -> T) -> T {
   struct Before(*mut c_void);
   impl Drop for Before {
      fn drop(&mut self) {
         APP.set(self.0);
      }
   }
   let _before = Before(APP.get());
   if !app.is_null() {
      APP.set(app);
   }
   build()
}

#[cfg(any(x86_desktop, target_os = "macos"))]
fn shared_app() -> Option<*mut c_void> {
   crate::redraw::app_on_this_thread()
}

#[cfg(not(any(x86_desktop, target_os = "macos")))]
const fn shared_app() -> Option<*mut c_void> {
   None
}

fn image_builders() -> Option<&'static ImgBuilders> {
   IMG.get().filter(|_| located())
}

fn new_image(found: &ImgBuilders, source: &str) -> Option<RawImg> {
   let (start, len) = (source.as_ptr(), source.len());
   if !found.takes_app {
      let new: Make2<RawImg, *const u8, usize> = function_at(found.element.make);
      return Some(RawImg::built(|out| unsafe { new(out, start, len) }));
   }
   let app = Some(APP.get())
      .filter(|app| !app.is_null())
      .or_else(shared_app)?;
   let new: Make3<RawImg, *const u8, usize, *mut c_void> = function_at(found.element.make);
   Some(RawImg::built(|out| unsafe { new(out, start, len, app) }))
}

fn image(source: &str, look: impl FnOnce(&Style)) -> Option<RawAnyElement> {
   let found = image_builders()?;
   let image = new_image(found, source)?;
   Some(finished(image, found.style, found.element.finish, look))
}

fn covering_image(source: &str, look: impl FnOnce(&Style)) -> Option<RawAnyElement> {
   const COVER: u8 = 2;
   let found = image_builders()?;
   let fit = found.fit?;
   let mut image = new_image(found, source)?;
   image.put(fit, COVER);
   Some(finished(image, found.style, found.element.finish, look))
}

pub(super) fn image_sized(source: &str, size: [u64; 2], round: u64) -> Option<RawAnyElement> {
   image(source, |s| {
      s.size(size);
      s.lengths(&s.at.border.corners, round);
      s.shrink(0.0);
   })
}

pub fn image_any(source: &str, width: f32, height: f32, round: f32) -> Option<RawAnyElement> {
   image_sized(source, [width, height].map(gpui_px), gpui_px(round))
}

pub fn image_placed(
   source: &str,
   left: f32,
   top: f32,
   width: f32,
   height: f32,
) -> Option<RawAnyElement> {
   image(source, |s| {
      s.size([width, height].map(gpui_px));
      s.place_at(gpui_px(left), gpui_px(top));
      s.shrink(0.0);
   })
}

pub fn image_behind(source: &str, opacity: f32) -> Option<RawAnyElement> {
   image_over(source, opacity, [W_FULL; 2], 0.0)
}

pub fn image_over(source: &str, opacity: f32, size: [u64; 2], round: f32) -> Option<RawAnyElement> {
   covering_image(source, |s| {
      s.size(size);
      s.place_at(0, 0);
      s.round(round);
      s.float(s.at.opacity, opacity);
   })
}

pub fn image_within(
   source: &str,
   opacity: f32,
   size: [u64; 2],
   [left, top, wide, tall]: [u64; 4],
) -> Option<RawAnyElement> {
   let image = covering_image(source, |s| {
      s.size([wide, tall]);
      s.place_at(left, top);
      s.float(s.at.opacity, opacity);
   })?;
   let frame = toolkit()?.div().styled(|s| {
      s.size(size);
      s.place_at(0, 0);
      s.set(s.at.overflow.x, HIDDEN);
      s.set(s.at.overflow.y, HIDDEN);
   });
   frame.holding(image)?.into_element()
}

pub fn color_behind(color: Hsla, inset: [f32; 4], round: f32) -> Option<RawAnyElement> {
   let sheet = toolkit()?.div().styled(|s| {
      s.place_at(0, 0);
      for (side, inset) in s.at.inset.into_iter().zip(inset) {
         s.length(side, gpui_px(inset));
      }
      s.round(round);
      s.solid_background(color);
   });
   sheet.into_element()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_app_before_comes_back() {
      let [one, two] = [8, 16].map(ptr::without_provenance_mut);
      let inside = with_app(one, || {
         let deeper = with_app(two, || APP.get());
         let kept = with_app(ptr::null_mut(), || APP.get());
         (deeper, kept, APP.get())
      });
      assert_eq!(inside, (two, one, one));
      assert!(APP.get().is_null());
   }
}
