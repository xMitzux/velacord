use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
   atomic::{
      AtomicBool,
      AtomicU64,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::wheel::{
   self,
   PER_LINE,
   Wheel,
};

type HandlerFn = unsafe extern "C" fn(*mut u8, *const u8, u8, *mut u8, *mut u8);
type LineHeightFn = unsafe extern "C" fn(*const u8) -> f32;

const EVENT_SIZE: usize = 0x1C;
const DELTA_LINES: u32 = 1;
const DELTA_X: usize = 4;
const DELTA_Y: usize = 8;

const SANE: std::ops::RangeInclusive<f32> = 1.0..=500.0;

struct Hooked {
   found:       Wheel,
   line_height: LineHeightFn,
   list:        HandlerFn,
   glide:       Option<HandlerFn>,
}

static HOOKED: OnceLock<Hooked> = OnceLock::new();
static ON: AtomicBool = AtomicBool::new(false);
static HOLDERS: Mutex<usize> = Mutex::new(0);
static WRITTEN: AtomicU64 = AtomicU64::new(PER_LINE.to_bits());

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("wheel::wheel", || wheel::wheel(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("wheel line height: {err}, the message list keeps its wheel distance");
         return;
      },
   };
   let list = match unsafe { image.hook_entry(found.list, list_detour as *const () as usize) } {
      Ok(trampoline) => trampoline,
      Err(err) => {
         log::warn!("wheel line height: {err}");
         return;
      },
   };
   let glide = found.glide.and_then(|glide| {
      match unsafe { image.hook_entry(glide, glide_detour as *const () as usize) } {
         Ok(trampoline) => Some(trampoline),
         Err(err) => {
            log::warn!("wheel line height: wheel glide: {err}");
            None
         },
      }
   });
   let hooked = unsafe {
      Hooked {
         found,
         line_height: std::mem::transmute::<usize, LineHeightFn>(found.line_height),
         list: std::mem::transmute::<usize, HandlerFn>(list),
         glide: glide.map(|glide| std::mem::transmute::<usize, HandlerFn>(glide)),
      }
   };
   let _ = HOOKED.set(hooked);
   log::info!("wheel line height: hooked @ {:#x}", found.list);
}

pub fn acquire() -> bool {
   if HOOKED.get().is_none() {
      return false;
   }
   let mut holders = HOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
   *holders += 1;
   ON.store(true, Ordering::Release);
   drop(holders);
   true
}

pub fn release() {
   let mut holders = HOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
   *holders = holders.saturating_sub(1);
   if *holders == 0 {
      ON.store(false, Ordering::Release);
   }
   drop(holders);
}

fn notch(lines: f32) -> bool {
   let notches = (lines / 3.0).abs();
   let whole = notches.round();
   whole >= 1.0 && (notches - whole).abs() <= 0.001
}

fn per_line(hooked: &Hooked, window: *mut u8) -> Option<f32> {
   let height = if ON.load(Ordering::Acquire) && !window.is_null() {
      let height = unsafe { (hooked.line_height)(window) };
      SANE.contains(&height).then_some(height)
   } else {
      None
   };
   let bits = height.map_or(PER_LINE, f64::from).to_bits();
   if WRITTEN.load(Ordering::Relaxed) != bits && write(hooked, bits) {
      WRITTEN.store(bits, Ordering::Relaxed);
   }
   height
}

fn write(hooked: &Hooked, bits: u64) -> bool {
   let Some(state) = phoenix_runtime::state() else {
      return false;
   };
   match unsafe {
      state
         .image
         .write_code(hooked.found.per_line, &bits.to_le_bytes())
   } {
      Ok(()) => true,
      Err(err) => {
         log::error!("wheel line height: {err}");
         false
      },
   }
}

extern "C" fn list_detour(
   this: *mut u8,
   event: *const u8,
   phase: u8,
   window: *mut u8,
   app: *mut u8,
) {
   let hooked = HOOKED.wait();
   let height = per_line(hooked, window);
   if let (Some(height), Some(step)) = (height, hooked.found.step)
      && !event.is_null()
   {
      let mut copy = unsafe { std::ptr::read_unaligned(event.cast::<[u8; EVENT_SIZE]>()) };
      let read = |copy: &[u8; EVENT_SIZE], at: usize| {
         f32::from_le_bytes([copy[at], copy[at + 1], copy[at + 2], copy[at + 3]])
      };
      let tag = u32::from_le_bytes([copy[0], copy[1], copy[2], copy[3]]);
      let lines = read(&copy, DELTA_Y);
      if tag == DELTA_LINES && !notch(lines) {
         #[expect(clippy::cast_possible_truncation, reason = "a few px per line")]
         let scale = height / step as f32;
         let mut scaled = lines * scale;
         if notch(scaled) {
            scaled += 0.01_f32.copysign(scaled);
         }
         let x = read(&copy, DELTA_X) * scale;
         copy[DELTA_X..DELTA_X + 4].copy_from_slice(&x.to_le_bytes());
         copy[DELTA_Y..DELTA_Y + 4].copy_from_slice(&scaled.to_le_bytes());
         unsafe { (hooked.list)(this, copy.as_ptr(), phase, window, app) };
         return;
      }
   }
   unsafe { (hooked.list)(this, event, phase, window, app) }
}

extern "C" fn glide_detour(
   this: *mut u8,
   event: *const u8,
   phase: u8,
   window: *mut u8,
   app: *mut u8,
) {
   let hooked = HOOKED.wait();
   per_line(hooked, window);
   if let Some(glide) = hooked.glide {
      unsafe { glide(this, event, phase, window, app) }
   }
}

#[cfg(test)]
mod tests {
   use super::notch;

   #[test]
   fn notches_are_whole_multiples_of_three() {
      assert!(notch(3.0));
      assert!(notch(-6.0));
      assert!(notch(3.002));
      assert!(!notch(1.5));
      assert!(!notch(4.5));
      assert!(!notch(0.0));
   }
}
