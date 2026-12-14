use std::sync::{
   OnceLock,
   atomic::{
      AtomicU32,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::voice_volume::sites;

type CurveFn = extern "C" fn(f32) -> f32;

const SLIDER_TOP: f32 = 200.0;
const MIN_FACTOR: f32 = 1.0;
const MAX_FACTOR: f32 = 5.0;

static FACTOR: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
static TO_SLIDER: OnceLock<CurveFn> = OnceLock::new();
static TO_VOLUME: OnceLock<CurveFn> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("voice_volume::sites", || sites(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("volume boost: {err}");
         return;
      },
   };
   for site in [found.menu_to_slider, found.drawn_to_slider, found.keys_to_slider] {
      if let Some(original) =
         unsafe { crate::hook_call::<CurveFn>(image, site, to_slider as *const () as usize, "volume boost slider") }
      {
         let _ = TO_SLIDER.set(original);
      }
   }
   for site in [found.keys_to_volume, found.dragged_to_volume] {
      if let Some(original) =
         unsafe { crate::hook_call::<CurveFn>(image, site, to_volume as *const () as usize, "volume boost volume") }
      {
         let _ = TO_VOLUME.set(original);
      }
   }
   if hooked() {
      log::info!("volume boost: hooked {found:x?}");
   }
}

fn hooked() -> bool {
   TO_SLIDER.get().is_some() && TO_VOLUME.get().is_some()
}

pub fn set_factor(factor: f32) -> bool {
   if !hooked() {
      return false;
   }
   let factor = if factor.is_finite() { factor.clamp(MIN_FACTOR, MAX_FACTOR) } else { MIN_FACTOR };
   FACTOR.store(factor.to_bits(), Ordering::Release);
   true
}

fn factor() -> f32 {
   f32::from_bits(FACTOR.load(Ordering::Acquire))
}

extern "C" fn to_slider(volume: f32) -> f32 {
   let Some(original) = TO_SLIDER.get() else {
      return volume;
   };
   let position = original(volume);
   let factor = factor();
   if factor <= MIN_FACTOR {
      return position;
   }
   let position = if position >= SLIDER_TOP && volume > 0.0 {
      (f64::from(volume) / 100.0).log10().mul_add(20.0 / 6.0, 1.0) * 100.0
   } else {
      f64::from(position)
   };
   (position.min(f64::from(SLIDER_TOP * factor)) / f64::from(factor)) as f32
}

extern "C" fn to_volume(position: f32) -> f32 {
   let Some(original) = TO_VOLUME.get() else {
      return position;
   };
   original(position * factor())
}
