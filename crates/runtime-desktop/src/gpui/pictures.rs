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
         ImgParts,
         img_parts,
      },
      svg::{
         BuildersOfSvg,
         builders_of_svg,
      },
   },
};

use super::{
   chrome::Hsla,
   raw::{
      FULL_WIDTH,
      RawElement,
      Scratch,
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
      LazyMap,
      get,
   },
   switches::ForNow,
};

type BareSvg = Scratch<{ layout::DRAWING_BYTES }>;
type BareImg = Scratch<{ layout::PICTURE_BYTES }>;

static SVG: OnceLock<BuildersOfSvg> = OnceLock::new();
static IMG: OnceLock<ImgParts> = OnceLock::new();

thread_local! {
   static APP: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
}

pub fn find_svg_parts(ix: &LazyMap<'_>) {
   let widget = Widget {
      name:     "Svg",
      without:  "icons show as text",
      size:     |found: &BuildersOfSvg| found.element.bytes,
      builders: |found| {
         let path = &mut found.path;
         found.element.calls().into_iter().chain([path]).collect()
      },
   };
   let found = get("svg::builders_of_svg", || builders_of_svg(ix));
   widget.keep(&SVG, found.map(Some));
}

pub fn find_img_parts(ix: &LazyMap<'_>) {
   let Some(kit) = toolkit() else {
      return;
   };
   let widget = Widget {
      name:     "Img",
      without:  "pictures aren't drawn",
      size:     |found: &ImgParts| found.element.bytes,
      builders: |found| found.element.calls().into(),
   };
   let interactivity = kit.layout.div.interactivity.bytes;
   let found = get("image::img_parts", || img_parts(ix, interactivity));
   widget.keep(&IMG, found.map(Some));
}

pub fn can_draw_svg() -> bool {
   SVG.get().is_some() && toolkit().is_some()
}

fn finished<const N: usize>(
   mut raw: Scratch<N>,
   box_of_style: usize,
   finish: usize,
   look: impl FnOnce(&Style),
) -> RawElement {
   if let Some(style) = Style::over(raw.pointer(box_of_style)) {
      look(&style);
   }
   let finish: Make1<RawElement, *mut Scratch<N>> = function_at(finish);
   RawElement::built(|out| unsafe { finish(out, &raw mut raw) })
}

pub fn svg_as_any(path: &'static str, size: u64, color: Hsla) -> Option<RawElement> {
   let (kit, found) = (toolkit()?, SVG.get()?);
   let new: Make1<BareSvg, *const c_void> = function_at(found.element.make);
   let set_path: Make3<BareSvg, *mut BareSvg, *const u8, usize> = function_at(found.path);
   let mut plain = BareSvg::built(|out| unsafe { new(out, kit.caller()) });
   let icon =
      BareSvg::built(|out| unsafe { set_path(out, &raw mut plain, path.as_ptr(), path.len()) });
   Some(finished(icon, found.style, found.element.finish, |s| {
      s.size([size; 2]);
      s.shrink(0.0);
      s.hsla(s.at.text.color, color);
   }))
}

pub fn inside_app<T>(app: *mut c_void, build: impl FnOnce() -> T) -> T {
   let app = if app.is_null() { APP.get() } else { app };
   let _app = ForNow::set(&APP, app);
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

fn image_builders() -> Option<&'static ImgParts> {
   IMG.get().filter(|_| located())
}

fn new_image(found: &ImgParts, source: &str) -> Option<BareImg> {
   let (start, len) = (source.as_ptr(), source.len());
   if !found.takes_app {
      let new: Make2<BareImg, *const u8, usize> = function_at(found.element.make);
      return Some(BareImg::built(|out| unsafe { new(out, start, len) }));
   }
   let app = Some(APP.get())
      .filter(|app| !app.is_null())
      .or_else(shared_app)?;
   let new: Make3<BareImg, *const u8, usize, *mut c_void> = function_at(found.element.make);
   Some(BareImg::built(|out| unsafe { new(out, start, len, app) }))
}

fn image(source: &str, look: impl FnOnce(&Style)) -> Option<RawElement> {
   let found = image_builders()?;
   let image = new_image(found, source)?;
   Some(finished(image, found.style, found.element.finish, look))
}

fn covering_image(source: &str, look: impl FnOnce(&Style)) -> Option<RawElement> {
   const COVER: u8 = 2;
   let found = image_builders()?;
   let fit = found.fit?;
   let mut image = new_image(found, source)?;
   image.put(fit, COVER);
   Some(finished(image, found.style, found.element.finish, look))
}

pub(super) fn picture_in_size(source: &str, size: [u64; 2], round: u64) -> Option<RawElement> {
   image(source, |s| {
      s.size(size);
      s.lengths(&s.at.border.corners, round);
      s.shrink(0.0);
   })
}

pub fn picture_as_any(source: &str, width: f32, height: f32, round: f32) -> Option<RawElement> {
   picture_in_size(source, [width, height].map(gpui_px), gpui_px(round))
}

#[cfg(x86_desktop)]
pub fn image_placed(
   source: &str,
   left: f32,
   top: f32,
   width: f32,
   height: f32,
) -> Option<RawElement> {
   image(source, |s| {
      s.size([width, height].map(gpui_px));
      s.place_at(gpui_px(left), gpui_px(top));
      s.shrink(0.0);
   })
}

pub fn image_behind(source: &str, opacity: f32) -> Option<RawElement> {
   image_over(source, opacity, [FULL_WIDTH; 2], 0.0)
}

pub fn image_over(source: &str, opacity: f32, size: [u64; 2], round: f32) -> Option<RawElement> {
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
) -> Option<RawElement> {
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

pub fn color_behind(color: Hsla, inset: [f32; 4], round: f32) -> Option<RawElement> {
   let sheet = toolkit()?.div().styled(|s| {
      s.place_at(0, 0);
      for (side, inset) in s.at.inset.into_iter().zip(inset) {
         s.length(side, gpui_px(inset));
      }
      s.round(round);
      s.plain_ground(color);
   });
   sheet.into_element()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_app_before_comes_back() {
      let [one, two] = [8, 16].map(ptr::without_provenance_mut);
      let inside = inside_app(one, || {
         let deeper = inside_app(two, || APP.get());
         let kept = inside_app(ptr::null_mut(), || APP.get());
         (deeper, kept, APP.get())
      });
      assert_eq!(inside, (two, one, one));
      assert!(APP.get().is_null());
   }
}
