use std::sync::{
   OnceLock,
   atomic::{
      AtomicU64,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::wheel::{
   self,
   LINE_STEP,
   Wheel,
};

use crate::{
   detour::{
      Original,
      function_at,
   },
   located::{
      self,
      LazyMap,
   },
   switches::{
      Flag,
      Users,
   },
};

type TurnedCall = unsafe extern "C" fn(*mut u8, *const Turn, u8, *mut u8, *mut u8);
type LineHeightCall = unsafe extern "C" fn(*const u8) -> f32;

const COUNTED_IN_LINES: u32 = 1;
const LINES_PER_NOTCH: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
struct Turn {
   unit: u32,
   x:    f32,
   y:    f32,
   rest: [u32; 4],
}

static PLACES: OnceLock<Wheel> = OnceLock::new();
static OVER_LIST: Original<TurnedCall> = Original::new();
static OVER_GLIDE: Original<TurnedCall> = Original::new();
static USERS: Users = Users::none();
static BY_TEXT: Flag = Flag::off();
static STORED: AtomicU64 = AtomicU64::new(LINE_STEP.to_bits());

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let places = match located::get("wheel::wheel", || wheel::wheel(ix)) {
      Ok(places) => PLACES.get_or_init(|| places),
      Err(err) => return log::warn!("wheel: {err}, the message list scrolls as far as before"),
   };
   if unsafe { OVER_LIST.at_entry(image, places.list, over_list, "wheel over the message list") } {
      log::info!("wheel: hooked at {:#x}", places.list);
   }
   if let Some(gliding) = places.gliding {
      unsafe { OVER_GLIDE.at_entry(image, gliding, over_glide, "wheel while gliding") };
   }
}

pub fn acquire() -> bool {
   OVER_LIST.is_hooked()
      && USERS.join(|| {
         BY_TEXT.turn(true);
         true
      })
}

pub fn release() {
   USERS.leave(|| {
      BY_TEXT.turn(false);
   });
}

fn line_of_text(places: &Wheel, window: *const u8) -> Option<f32> {
   if window.is_null() || !BY_TEXT.is_on() {
      return None;
   }
   let height = unsafe { function_at::<LineHeightCall>(places.height_of_line)(window) };
   (1.0..=500.0).contains(&height).then_some(height)
}

fn store(places: &Wheel, distance: f64) {
   let bits = distance.to_bits();
   if STORED.load(Ordering::Relaxed) == bits {
      return;
   }
   if let Some(state) = phoenix_runtime::state() {
      match unsafe {
         state
            .image
            .write_code(places.line_step, &distance.to_le_bytes())
      } {
         Ok(()) => STORED.store(bits, Ordering::Relaxed),
         Err(err) => log::error!("wheel: {err}"),
      }
   }
}

fn follow_text(places: &Wheel, window: *const u8) -> Option<f32> {
   let height = line_of_text(places, window);
   store(places, height.map_or(LINE_STEP, f64::from));
   height
}

fn is_notch(lines: f32) -> bool {
   let notches = lines.abs() / LINES_PER_NOTCH;
   notches.round() >= 1.0 && (notches - notches.round()).abs() <= 0.001
}

impl Turn {
   fn stretched(self, factor: f32) -> Option<Self> {
      if self.unit != COUNTED_IN_LINES || is_notch(self.y) {
         return None;
      }
      let y = self.y * factor;
      let nudge = if is_notch(y) {
         0.01_f32.copysign(y)
      } else {
         0.0
      };
      Some(Self {
         x: self.x * factor,
         y: y + nudge,
         ..self
      })
   }
}

extern "C" fn over_list(
   list: *mut u8,
   turn: *const Turn,
   phase: u8,
   window: *mut u8,
   app: *mut u8,
) {
   let places = PLACES.wait();
   let height = follow_text(places, window);
   #[expect(
      clippy::cast_possible_truncation,
      reason = "only a few px for each line"
   )]
   let factor = height
      .zip(places.step)
      .map(|(height, step)| height / step as f32);
   let own = factor
      .filter(|_| !turn.is_null())
      .and_then(|factor| unsafe { turn.read_unaligned() }.stretched(factor));
   let turn = own.as_ref().map_or(turn, std::ptr::from_ref);
   unsafe { OVER_LIST.function()(list, turn, phase, window, app) }
}

extern "C" fn over_glide(
   list: *mut u8,
   turn: *const Turn,
   phase: u8,
   window: *mut u8,
   app: *mut u8,
) {
   follow_text(PLACES.wait(), window);
   unsafe { OVER_GLIDE.function()(list, turn, phase, window, app) }
}

#[cfg(test)]
mod tests {
   use super::*;

   const fn turn(unit: u32, y: f32) -> Turn {
      Turn {
         unit,
         x: 2.0,
         y,
         rest: [7; 4],
      }
   }

   #[test]
   fn a_wheel_notch_is_three_lines() {
      for lines in [3.0, -6.0, 3.002] {
         assert!(is_notch(lines), "{lines}");
      }
      for lines in [1.5, 4.5, 0.0] {
         assert!(!is_notch(lines), "{lines}");
      }
   }

   #[test]
   fn only_fine_turns_counted_in_lines_are_stretched() {
      assert_eq!(turn(0, 1.0).stretched(2.0), None);
      assert_eq!(turn(COUNTED_IN_LINES, 3.0).stretched(2.0), None);
      let fine = turn(COUNTED_IN_LINES, 1.0).stretched(2.0);
      assert_eq!(
         fine,
         Some(Turn {
            unit: 1,
            x:    4.0,
            y:    2.0,
            rest: [7; 4],
         })
      );
   }

   #[test]
   fn a_stretched_turn_never_looks_like_a_notch() {
      let turned = turn(COUNTED_IN_LINES, -1.5)
         .stretched(2.0)
         .expect("stretched");
      assert!((turned.y + 3.01).abs() < 0.0001);
      assert!(!is_notch(turned.y));
   }

   #[test]
   fn the_event_has_discords_size() {
      assert_eq!(size_of::<Turn>(), 0x1C);
   }
}
