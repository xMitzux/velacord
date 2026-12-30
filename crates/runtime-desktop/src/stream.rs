use std::{
   ffi::c_void,
   sync::{
      Mutex,
      OnceLock,
      atomic::{
         AtomicU32,
         Ordering,
      },
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::stream::{
   FEATURES_OF_STREAM,
   HdCheck,
   QualityGates,
};

use crate::{
   detour::{
      Original,
      function_at,
   },
   located::{
      LazyMap,
      STREAM_QUALITY,
      STREAM_SHAPE,
   },
   modal,
   switches::{
      Flag,
      locked,
   },
};

type AllowedCall = unsafe extern "C" fn(who: *const u8, what: u8) -> u8;
type PerksCall = unsafe extern "C" fn(perks: *mut u8, store: *const u8) -> *mut u8;
type SettleCall = unsafe extern "C" fn(*mut Quality, *const u8, *const Quality) -> *mut Quality;
type PickCall = unsafe extern "C" fn(kind: u32, value: u32, app: *mut c_void);

const FIXED_SIZE: u32 = 1;
const KIND_LIMIT: u32 = 3;
const MOST_RATE: u32 = 240;
const BITS_PER_KILOBIT: u32 = 1000;
const LOCKED_KINDS: u32 = 2;
const SHOWN_FRESH: Duration = Duration::from_secs(60);
const SETTLES: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Quality {
   kind:  u32,
   wide:  u32,
   tall:  u32,
   rate:  u32,
   least: u32,
   start: u32,
   most:  u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shape {
   pub height:   Option<u16>,
   pub rate:     Option<u16>,
   pub kilobits: Option<u32>,
}

static ALLOWED: Original<AllowedCall> = Original::new();
static PERKS: Original<PerksCall> = Original::new();
static SETTLE: Original<SettleCall> = Original::new();
static QUALITY: OnceLock<QualityGates> = OnceLock::new();
static IS_STREAM: OnceLock<isize> = OnceLock::new();
static PICK: OnceLock<PickCall> = OnceLock::new();
static IS_UNLOCKED: Flag = Flag::off();
static HEIGHT: AtomicU32 = AtomicU32::new(0);
static RATE: AtomicU32 = AtomicU32::new(0);
static KILOBITS: AtomicU32 = AtomicU32::new(0);
static SHOWN: Mutex<Option<(u32, u32, Instant)>> = Mutex::new(None);
static TURN: AtomicU32 = AtomicU32::new(0);
static RENEW: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = match STREAM_QUALITY.get(ix) {
      Ok(found) => QUALITY.get_or_init(|| found),
      Err(err) => return log::warn!("trouble with the stream quality: {err}"),
   };
   let (HdCheck::Check(check) | HdCheck::Feature(check)) = found.hd;
   unsafe {
      ALLOWED.at_entry(image, check, is_allowed, "stream hd");
      PERKS.at_builder(image, found.perks, perks_made, "stream perks");
   }
}

pub fn install_shape(image: &Image<'static>, ix: &LazyMap<'_>) {
   match STREAM_SHAPE.get(ix) {
      Ok(found) => {
         IS_STREAM.get_or_init(|| found.is_stream);
         unsafe { SETTLE.at_builder(image, found.settle, settle, "stream size") };
      },
      Err(err) => log::warn!("stream size: {err}"),
   }
}

pub fn shapes() -> bool {
   SETTLE.is_hooked()
}

pub fn reshape(shape: Shape) {
   let changed = [
      (&HEIGHT, shape.height.unwrap_or(0).into()),
      (&RATE, shape.rate.unwrap_or(0).into()),
      (&KILOBITS, shape.kilobits.unwrap_or(0)),
   ]
   .into_iter()
   .fold(false, |changed, (held, new)| {
      held.swap(new, Ordering::AcqRel) != new || changed
   });
   if changed {
      renew_soon();
   }
}

pub const fn can_pick(kind: u32) -> bool {
   kind < LOCKED_KINDS
}

pub fn found_pick(at: usize) {
   PICK.get_or_init(|| function_at(at));
}

pub fn showed(kind: u32, value: u32) {
   *locked(&SHOWN) = Some((kind, value, Instant::now()));
}

fn renew_soon() {
   let shown = locked(&SHOWN).is_some_and(|(.., at)| at.elapsed() < SHOWN_FRESH);
   if PICK.get().is_none() || !shown {
      return;
   }
   let turn = TURN.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
   let later = thread::Builder::new().name("velacord-stream".to_owned());
   let started = later.spawn(move || {
      thread::sleep(SETTLES);
      if TURN.load(Ordering::Acquire) == turn {
         RENEW.turn(true);
         modal::redraw_overlays();
      }
   });
   if let Err(err) = started {
      log::warn!("stream size: the new numbers wait for the next stream: {err}");
   }
}

pub unsafe fn renew(app: *mut c_void) {
   if app.is_null() || !RENEW.turn(false) {
      return;
   }
   let shown = locked(&SHOWN).take();
   if let (Some(pick), Some((kind, value, _))) = (PICK.get(), shown)
      && can_pick(kind)
   {
      log::info!("stream size: asking Discord to use the new numbers now");
      unsafe { pick(kind, value, app) };
   }
}

impl Quality {
   const fn is_known(&self) -> bool {
      self.kind <= KIND_LIMIT
         && self.rate > 0
         && self.rate <= MOST_RATE
         && self.least <= self.start
         && self.start <= self.most
   }

   const fn shaped(mut self, height: u32, rate: u32, kilobits: u32) -> Self {
      if height > 0 {
         self.kind = FIXED_SIZE;
         self.tall = height.next_multiple_of(2);
         self.wide = (self.tall * 16).div_ceil(9).next_multiple_of(2);
      }
      if rate > 0 {
         self.rate = rate;
      }
      if kilobits > 0 {
         self.most = kilobits * BITS_PER_KILOBIT;
         if self.start > self.most {
            self.start = self.most;
         }
         if self.least > self.most {
            self.least = self.most;
         }
      }
      self
   }
}

unsafe extern "C" fn settle(
   out: *mut Quality,
   connection: *const u8,
   asked: *const Quality,
) -> *mut Quality {
   let settled = unsafe { SETTLE.function()(out, connection, asked) };
   if unsafe { connection.offset(*IS_STREAM.wait()).read() } == 1 {
      let usual = unsafe { out.read_unaligned() };
      let made = usual.shaped(
         HEIGHT.load(Ordering::Acquire),
         RATE.load(Ordering::Acquire),
         KILOBITS.load(Ordering::Acquire),
      );
      if made != usual && usual.is_known() {
         unsafe { out.write_unaligned(made) };
         log::info!("stream size: {usual:?} becomes {made:?}");
      }
   }
   settled
}

pub fn ready() -> bool {
   ALLOWED.is_hooked() && PERKS.is_hooked()
}

pub fn unlock(on: bool) {
   IS_UNLOCKED.turn(on);
}

fn is_quality(gate: HdCheck, what: u8) -> bool {
   match gate {
      HdCheck::Check(_) => true,
      HdCheck::Feature(_) => FEATURES_OF_STREAM.contains(&what),
   }
}

unsafe extern "C" fn is_allowed(who: *const u8, what: u8) -> u8 {
   if IS_UNLOCKED.is_on() && is_quality(QUALITY.wait().hd, what) {
      return 1;
   }
   unsafe { ALLOWED.function()(who, what) }
}

unsafe extern "C" fn perks_made(perks: *mut u8, store: *const u8) -> *mut u8 {
   let made = unsafe { PERKS.function()(perks, store) };
   if IS_UNLOCKED.is_on() && !made.is_null() {
      let found = QUALITY.wait();
      for perk in [found.stream_mid, found.stream_high] {
         unsafe { made.add(perk.into()).write(1) };
      }
   }
   made
}

#[cfg(test)]
mod tests {
   use super::*;

   const USUAL: Quality = Quality {
      kind:  1,
      wide:  1920,
      tall:  1080,
      rate:  60,
      least: 500_000,
      start: 600_000,
      most:  9_000_000,
   };

   #[test]
   fn only_stream_features_are_opened() {
      let other = (0..=u8::MAX).find(|what| !FEATURES_OF_STREAM.contains(what));
      let other = other.expect("Discord has more features");
      assert!(is_quality(HdCheck::Check(1), other));
      assert!(!is_quality(HdCheck::Feature(1), other));
      assert!(
         FEATURES_OF_STREAM
            .iter()
            .all(|&what| is_quality(HdCheck::Feature(1), what))
      );
   }

   #[test]
   fn only_the_first_kinds_can_be_picked() {
      assert!((0..LOCKED_KINDS).all(can_pick));
      assert!(!can_pick(LOCKED_KINDS));
   }

   #[test]
   fn nothing_chosen_keeps_discords_numbers() {
      assert_eq!(USUAL.shaped(0, 0, 0), USUAL);
   }

   #[test]
   fn numbers_that_make_no_sense_are_left_alone() {
      assert!(USUAL.is_known());
      assert!(USUAL.shaped(480, 5, 500).is_known());
      assert!(!Quality { kind: 9, ..USUAL }.is_known());
      assert!(!Quality { rate: 0, ..USUAL }.is_known());
      assert!(
         !Quality {
            rate: 1080,
            ..USUAL
         }
         .is_known()
      );
      assert!(!Quality { most: 60, ..USUAL }.is_known());
      assert!(
         !Quality {
            least: 700_000,
            ..USUAL
         }
         .is_known()
      );
   }

   #[test]
   fn an_own_height_gives_a_wide_picture() {
      let sizes = [
         (900, 1600),
         (1440, 2560),
         (2160, 3840),
         (480, 854),
         (721, 1284),
      ]
      .map(|(height, _)| USUAL.shaped(height, 0, 0));
      let sides = sizes.map(|made| (made.wide, made.tall));
      assert_eq!(sides, [
         (1600, 900),
         (2560, 1440),
         (3840, 2160),
         (854, 480),
         (1284, 722)
      ]);
      assert!(
         sizes
            .iter()
            .all(|made| made.rate == 60 && made.most == 9_000_000)
      );
   }

   #[test]
   fn the_whole_screen_becomes_a_fixed_size() {
      let screen = Quality {
         kind: 3,
         wide: 0,
         tall: 0,
         ..USUAL
      };
      assert_eq!(screen.shaped(0, 30, 0).kind, 3);
      assert_eq!(screen.shaped(1440, 0, 0), Quality {
         wide: 2560,
         tall: 1440,
         ..USUAL
      });
   }

   #[test]
   fn a_low_bitrate_pulls_the_others_down() {
      let made = USUAL.shaped(0, 0, 400);
      assert_eq!(
         (made.least, made.start, made.most),
         (400_000, 400_000, 400_000)
      );
      let made = USUAL.shaped(0, 0, 20_000);
      assert_eq!(
         (made.least, made.start, made.most),
         (500_000, 600_000, 20_000_000)
      );
   }
}
