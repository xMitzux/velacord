use std::ffi::c_void;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::post_bar;

use crate::{
   arrange,
   detour::Original,
   gpui::{
      self,
      ClosureTable,
      RawElement,
      RcParts,
      Style,
   },
   located::{
      self,
      LazyMap,
      OrWarn,
   },
};

type NameEntry = unsafe extern "C" fn(*mut c_void, *const u8, usize) -> *mut c_void;
type StyleCall = unsafe extern "C" fn(*mut *mut c_void) -> *mut u8;

type ShowCall = unsafe extern "C" fn(*mut u64, usize, usize, usize) -> usize;
type EmptyCall = unsafe extern "C" fn() -> *mut c_void;
type DrawnCall = unsafe extern "C" fn(
   *mut u64,
   *const u8,
   usize,
   *mut RcParts,
   *const ClosureTable,
   *mut c_void,
) -> *mut u64;

const FILL: &[u8] = b"post-bar-fill";
const NO_FILL: u64 = u64::MAX;
const CLEAR_BELOW: f32 = 0.99;

static NAME: Original<NameEntry> = Original::new();
static STYLE: Original<StyleCall> = Original::new();
static SHOW: Original<ShowCall> = Original::new();
static DRAWN: Original<DrawnCall> = Original::new();
static EMPTY: Original<EmptyCall> = Original::new();
static BACKDROP: ClosureTable = ClosureTable::for_u64(backdrop as *const c_void);

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let bar = located::get("post_bar::post_bar", || post_bar::post_bar(ix));
   let Some(bar) = bar.or_warn("post bar", "") else {
      return;
   };
   let fill = located::get("post_bar::fill", || post_bar::post_fill(ix));
   STYLE.point_at(bar.style);
   if !unsafe { NAME.at_call(image, bar.named, name, "post bar") } {
      return;
   }
   log::info!("post bar: hooked its name @ {:#x}", bar.named);
   if let Some(fill) = fill.or_warn("post bar", "it stays one color") {
      DRAWN.point_at(fill.drawn);
      EMPTY.point_at(fill.empty);
      if unsafe { SHOW.at_call(image, fill.shown, show, "post bar fill") } {
         log::info!("post bar: hooked its fill @ {:#x}", fill.shown);
      }
   }
}

unsafe extern "C" fn show(fill: *mut u64, post: usize, flag: usize, rest: usize) -> usize {
   let is_plain = !fill.is_null() && unsafe { fill.read_unaligned() } == NO_FILL;
   if is_plain
      && arrange::frame_color().is_some()
      && let (Some(drawn), Some(empty)) = (DRAWN.known(), EMPTY.known())
      && let Some(capture) = gpui::new_rc_number(0)
   {
      let (name, len) = (FILL.as_ptr(), FILL.len());
      unsafe { drawn(fill, name, len, capture, &raw const BACKDROP, empty()) };
   }
   unsafe { SHOW.function()(fill, post, flag, rest) }
}

unsafe extern "C" fn backdrop(
   out: *mut RawElement,
   _data: *const u8,
   _window: usize,
   _app: usize,
) -> *mut RawElement {
   let shown = arrange::chat_backdrop().or_else(|| gpui::bare_box().and_then(gpui::box_as_any));
   if let Some(shown) = shown {
      unsafe { out.write(shown) };
   }
   out
}

unsafe extern "C" fn name(bar: *mut c_void, name: *const u8, len: usize) -> *mut c_void {
   let mut bar = unsafe { NAME.function()(bar, name, len) };
   if let Some(under) = arrange::frame_color()
      && let Some(style) = STYLE.known()
      && !bar.is_null()
      && let Some(style) = Style::over(unsafe { style(&raw mut bar) })
   {
      if SHOW.is_hooked() {
         style.lengths(&style.at.border.widths, gpui::gpui_px(0.0));
      }
      let over = style.read_solid_background();
      if let Some(solid) = over.and_then(|over| covered(over, under)) {
         style.plain_ground(solid);
      }
   }
   bar
}

fn covered(over: [f32; 4], under: [f32; 4]) -> Option<[f32; 4]> {
   let [hue, saturation, lightness, alpha] = over;
   if !over.iter().all(|part| (0.0..=1.0).contains(part)) || alpha >= CLEAR_BELOW {
      return None;
   }
   let front = crate::voice_colors::hsla_to_rgb([hue, saturation, lightness]);
   let back = crate::voice_colors::hsla_to_rgb([under[0], under[1], under[2]]);
   let mixed = [0, 1, 2].map(|at| front[at].mul_add(alpha, back[at] * (1.0 - alpha)));
   let [hue, saturation, lightness] = crate::voice_colors::rgb_as_hsla(mixed);
   Some([hue, saturation, lightness, 1.0])
}

#[cfg(test)]
mod tests {
   use super::*;

   const WHITE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

   #[test]
   fn a_solid_bar_stays_as_it_is() {
      assert_eq!(covered([0.6, 0.5, 0.2, 1.0], WHITE), None);
   }

   #[test]
   fn a_clear_bar_gets_the_color_behind_it() {
      assert_eq!(covered([0.6, 0.5, 0.2, 0.0], WHITE), Some(WHITE));
   }

   #[test]
   fn a_half_clear_bar_lands_in_between() {
      let [_, _, lightness, alpha] =
         covered([0.0, 0.0, 0.0, 0.5], WHITE).expect("it is see-through");
      assert!((lightness - 0.5).abs() < 0.001);
      assert!((alpha - 1.0).abs() < f32::EPSILON);
   }

   #[test]
   fn something_that_is_no_color_is_left_alone() {
      assert_eq!(covered([7.0, 0.5, 0.2, 0.3], WHITE), None);
      assert_eq!(covered([f32::NAN, 0.5, 0.2, 0.3], WHITE), None);
   }
}
