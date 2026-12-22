use std::{
   ffi::c_void,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU32,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::stream::{
   HdGate,
   STREAM_FEATURES,
};

type GateFn = unsafe extern "C" fn(*const u8, u8) -> u8;
type PerksFn = unsafe extern "C" fn(*mut u8, *const u8) -> *mut u8;
type PickFn = unsafe extern "C" fn(kind: u32, value: u32, app: *mut c_void);
type SettleFn = unsafe extern "C" fn(*mut Quality, *const u8, *const Quality) -> *mut Quality;

const FIXED_SIZE: u32 = 1;
const MOST_KIND: u32 = 3;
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

static UNLOCKED: AtomicBool = AtomicBool::new(false);
static GATE: OnceLock<(GateFn, bool)> = OnceLock::new();
static PERKS: OnceLock<(PerksFn, u8, u8)> = OnceLock::new();
static SETTLE: OnceLock<(SettleFn, isize)> = OnceLock::new();
static HEIGHT: AtomicU32 = AtomicU32::new(0);
static RATE: AtomicU32 = AtomicU32::new(0);
static KILOBITS: AtomicU32 = AtomicU32::new(0);
static PICK: OnceLock<PickFn> = OnceLock::new();
static SHOWN: Mutex<Option<(u32, u32, Instant)>> = Mutex::new(None);
static TURN: AtomicU32 = AtomicU32::new(0);
static RENEW: AtomicBool = AtomicBool::new(false);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::STREAM_QUALITY.get(ix) {
      Ok(found) => found,
      Err(err) => return log::warn!("stream quality: {err}"),
   };
   let (target, feature) = match found.hd {
      HdGate::Check(at) => (at, false),
      HdGate::Feature(at) => (at, true),
   };
   if let Some(original) =
      unsafe { crate::hook::<GateFn>(image, target, gate as *const () as usize, "stream hd") }
   {
      let _ = GATE.set((original, feature));
   }
   let perks_hook = unsafe {
      crate::hook_sret::<PerksFn>(
         image,
         found.perks,
         perks as *const () as usize,
         "stream perks",
      )
   };
   if let Some(original) = perks_hook {
      let _ = PERKS.set((original, found.stream_mid, found.stream_high));
   }
}

pub fn install_shape(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::STREAM_SHAPE.get(ix) {
      Ok(found) => found,
      Err(err) => return log::warn!("stream size: {err}"),
   };
   let hooked = unsafe {
      crate::hook_sret::<SettleFn>(
         image,
         found.settle,
         settle as *const () as usize,
         "stream size",
      )
   };
   if let Some(original) = hooked {
      let _ = SETTLE.set((original, found.is_stream));
   }
}

pub fn shapes() -> bool {
   SETTLE.get().is_some()
}

pub fn reshape(shape: Shape) {
   let changed = [
      (&HEIGHT, shape.height.unwrap_or(0).into()),
      (&RATE, shape.rate.unwrap_or(0).into()),
      (&KILOBITS, shape.kilobits.unwrap_or(0)),
   ]
   .into_iter()
   .fold(false, |changed, (held, new)| held.swap(new, Ordering::AcqRel) != new || changed);
   if changed {
      renew_soon();
   }
}

pub const fn can_pick(kind: u32) -> bool {
   kind < LOCKED_KINDS
}

pub fn found_pick(at: usize) {
   let _ = PICK.set(unsafe { std::mem::transmute::<usize, PickFn>(at) });
}

pub fn showed(kind: u32, value: u32) {
   *SHOWN.lock().unwrap_or_else(PoisonError::into_inner) = Some((kind, value, Instant::now()));
}

fn renew_soon() {
   let shown = SHOWN
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .is_some_and(|(.., at)| at.elapsed() < SHOWN_FRESH);
   if PICK.get().is_none() || !shown {
      return;
   }
   let turn = TURN.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
   let _ = std::thread::Builder::new()
      .name("velacord-stream".to_owned())
      .spawn(move || {
         std::thread::sleep(SETTLES);
         if TURN.load(Ordering::Acquire) == turn {
            RENEW.store(true, Ordering::Release);
            crate::modal::refresh_overlays();
         }
      });
}

pub unsafe fn renew(app: *mut c_void) {
   if app.is_null() || !RENEW.swap(false, Ordering::AcqRel) {
      return;
   }
   let shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner).take();
   if let (Some(pick), Some((kind, value, _))) = (PICK.get(), shown)
      && can_pick(kind)
   {
      log::info!("stream size: asking Discord to use the new numbers now");
      unsafe { pick(kind, value, app) };
   }
}

impl Quality {
   const fn is_known(&self) -> bool {
      self.kind <= MOST_KIND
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

extern "C" fn settle(
   out: *mut Quality,
   connection: *const u8,
   asked: *const Quality,
) -> *mut Quality {
   let &(original, is_stream) = SETTLE.wait();
   let settled = unsafe { original(out, connection, asked) };
   if unsafe { connection.offset(is_stream).read() } == 1 {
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
   GATE.get().is_some() && PERKS.get().is_some()
}

pub fn unlock(on: bool) {
   UNLOCKED.store(on, Ordering::Release);
}

extern "C" fn gate(ctx: *const u8, arg: u8) -> u8 {
   let &(original, feature) = GATE.wait();
   if UNLOCKED.load(Ordering::Acquire) && (!feature || STREAM_FEATURES.contains(&arg)) {
      return 1;
   }
   unsafe { original(ctx, arg) }
}

extern "C" fn perks(out: *mut u8, store: *const u8) -> *mut u8 {
   let &(original, mid, high) = PERKS.wait();
   let built = unsafe { original(out, store) };
   if UNLOCKED.load(Ordering::Acquire) && !built.is_null() {
      unsafe {
         built.add(usize::from(mid)).write(1);
         built.add(usize::from(high)).write(1);
      }
   }
   built
}

#[cfg(test)]
mod tests {
   use super::Quality;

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
   fn nothing_chosen_keeps_discords_numbers() {
      assert_eq!(USUAL.shaped(0, 0, 0), USUAL);
   }

   #[test]
   fn numbers_that_make_no_sense_are_left_alone() {
      assert!(USUAL.is_known());
      assert!(USUAL.shaped(480, 5, 500).is_known());
      assert!(!Quality { kind: 9, ..USUAL }.is_known());
      assert!(!Quality { rate: 0, ..USUAL }.is_known());
      assert!(!Quality { rate: 1080, ..USUAL }.is_known());
      assert!(!Quality { most: 60, ..USUAL }.is_known());
   }

   #[test]
   fn an_own_height_gives_a_wide_picture() {
      let sizes = [(900, 1600), (1440, 2560), (2160, 3840), (480, 854), (721, 1284)]
         .map(|(height, _)| USUAL.shaped(height, 0, 0));
      let sides = sizes.map(|made| (made.wide, made.tall));
      assert_eq!(sides, [(1600, 900), (2560, 1440), (3840, 2160), (854, 480), (1284, 722)]);
      assert!(sizes.iter().all(|made| made.rate == 60 && made.most == 9_000_000));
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
      assert_eq!((made.least, made.start, made.most), (400_000, 400_000, 400_000));
      let made = USUAL.shaped(0, 0, 20_000);
      assert_eq!((made.least, made.start, made.most), (500_000, 600_000, 20_000_000));
   }
}
