use std::{
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::post_bar;

use crate::gpui::{
   ClosureTable,
   RawElement,
   RcInner,
   Style,
};

type NameFn = unsafe extern "C" fn(*mut c_void, *const u8, usize) -> *mut c_void;
type StyleFn = unsafe extern "C" fn(*mut *mut c_void) -> *mut u8;

type ShowFn = unsafe extern "C" fn(*mut u64, usize, usize, usize) -> usize;
type EmptyFn = unsafe extern "C" fn() -> *mut c_void;
type DrawnFn = unsafe extern "C" fn(
   *mut u64,
   *const u8,
   usize,
   *mut RcInner,
   *const ClosureTable,
   *mut c_void,
) -> *mut u64;

const FILL: &[u8] = b"post-bar-fill";
const NO_FILL: u64 = u64::MAX;
const CLEAR_BELOW: f32 = 0.99;

static NAME: OnceLock<NameFn> = OnceLock::new();
static STYLE: OnceLock<StyleFn> = OnceLock::new();
static SHOW: OnceLock<ShowFn> = OnceLock::new();
static DRAWN: OnceLock<(DrawnFn, EmptyFn)> = OnceLock::new();
static BACKDROP: ClosureTable = ClosureTable::sized(backdrop as *const c_void, 8, 8);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::get("post_bar::post_bar", || post_bar::post_bar(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("post bar: {err}");
         return;
      },
   };
   let fill = crate::located::get("post_bar::fill", || post_bar::post_fill(ix));
   let _ = STYLE.set(unsafe { std::mem::transmute::<usize, StyleFn>(found.style) });
   let Some(orig) = (unsafe {
      crate::detour::hook_call::<NameFn>(
         image,
         found.named,
         name_detour as *const () as usize,
         "post bar",
      )
   }) else {
      return;
   };
   let _ = NAME.set(orig);
   log::info!("post bar: hooked its name @ {:#x}", found.named);
   match fill {
      Ok(fill) => install_fill(image, fill),
      Err(err) => log::warn!("post bar: {err}, it stays one color"),
   }
}

fn install_fill(image: &Image<'static>, found: post_bar::PostFill) {
   let _ = DRAWN.set(unsafe {
      (
         std::mem::transmute::<usize, DrawnFn>(found.drawn),
         std::mem::transmute::<usize, EmptyFn>(found.empty),
      )
   });
   let Some(orig) = (unsafe {
      crate::detour::hook_call::<ShowFn>(
         image,
         found.shown,
         show_detour as *const () as usize,
         "post bar fill",
      )
   }) else {
      return;
   };
   let _ = SHOW.set(orig);
   log::info!("post bar: hooked its fill @ {:#x}", found.shown);
}

unsafe extern "C" fn show_detour(fill: *mut u64, post: usize, flag: usize, rest: usize) -> usize {
   if crate::arrange::frame_color().is_some()
      && !fill.is_null()
      && unsafe { fill.read_unaligned() } == NO_FILL
      && let Some((drawn, empty)) = DRAWN.get()
      && let Some(capture) = crate::gpui::alloc_rc_u64(0)
   {
      unsafe {
         drawn(
            fill,
            FILL.as_ptr(),
            FILL.len(),
            capture,
            &raw const BACKDROP,
            empty(),
         )
      };
   }
   unsafe { SHOW.wait()(fill, post, flag, rest) }
}

unsafe extern "C" fn backdrop(
   out: *mut RawElement,
   _data: *const u8,
   _window: usize,
   _app: usize,
) -> *mut RawElement {
   let shown = crate::arrange::chat_backdrop()
      .or_else(|| crate::gpui::raw_div().and_then(crate::gpui::div_any));
   if let Some(shown) = shown {
      unsafe { out.write(shown) };
   }
   out
}

unsafe extern "C" fn name_detour(bar: *mut c_void, name: *const u8, len: usize) -> *mut c_void {
   let mut bar = unsafe { NAME.wait()(bar, name, len) };
   if let Some(under) = crate::arrange::frame_color()
      && let Some(style) = STYLE.get()
      && !bar.is_null()
      && let Some(style) = Style::over(unsafe { style(&raw mut bar) })
   {
      if SHOW.get().is_some() {
         style.lengths(&style.at.border.widths, crate::gpui::gpui_px(0.0));
      }
      if let Some(solid) = style
         .read_solid_background()
         .and_then(|over| covered(over, under))
      {
         style.solid_background(solid);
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
   let [hue, saturation, lightness] = crate::voice_colors::rgb_to_hsla(mixed);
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
