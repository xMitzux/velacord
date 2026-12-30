use std::{
   ptr,
   sync::{
      Mutex,
      OnceLock,
      atomic::{
         AtomicU8,
         AtomicU64,
         AtomicUsize,
         Ordering::{
            AcqRel,
            Acquire,
            Relaxed,
            Release,
         },
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::shared::millis;

use crate::{
   detour::{
      Original,
      function_at,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   redraw,
   switches::locked,
};

type Draw = unsafe fn(*const usize, usize, usize, usize) -> usize;
type Ping = unsafe fn(*const usize);

struct Known {
   force_render: usize,
   ping:         Ping,
}

static DRAW: Original<Draw> = Original::new();
static KNOWN: OnceLock<Known> = OnceLock::new();
static WINDOWS: Mutex<Vec<Window>> = Mutex::new(Vec::new());
static FORCED_UNTIL: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Window {
   status:    Counted,
   ping:      Counted,
   requested: Counted,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
struct Counted(usize);

impl Counted {
   unsafe fn hold(self) {
      let count = ptr::with_exposed_provenance_mut(self.0);
      unsafe { AtomicUsize::from_ptr(count) }.fetch_add(1, Relaxed);
   }

   const fn value<T>(self) -> *mut T {
      const HEAD: usize = 0x10;
      ptr::with_exposed_provenance_mut(self.0 + HEAD)
   }
}

struct Status(&'static AtomicU8);

impl Status {
   const DRAWING: u8 = 1;
   const DRAWING_THEN_AGAIN: u8 = 2;
   const REQUESTED: u8 = 5;
   const RESTING: u8 = 7;

   const unsafe fn of(window: Window) -> Self {
      Self(unsafe { AtomicU8::from_ptr(window.status.value()) })
   }

   fn go(&self, from: u8, to: u8) -> bool {
      self.0.compare_exchange(from, to, AcqRel, Acquire).is_ok()
   }

   fn again(&self) -> bool {
      self.go(Self::DRAWING, Self::DRAWING_THEN_AGAIN)
   }
}

impl Window {
   fn keep(self) {
      let mut windows = locked(&WINDOWS);
      if windows.contains(&self) {
         return;
      }
      for counted in [self.status, self.ping, self.requested] {
         unsafe { counted.hold() };
      }
      windows.push(self);
   }

   fn request(self, ping: Ping) {
      let status = unsafe { Status::of(self) };
      if !status.go(Status::RESTING, Status::REQUESTED) {
         status.again();
         return;
      }
      let mut now = libc::timespec {
         tv_sec:  0,
         tv_nsec: 0,
      };
      let requested = self.requested.value::<i64>();
      unsafe {
         libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now);
         requested.write(now.tv_sec);
         let nanoseconds = now.tv_nsec.try_into().unwrap_or(0);
         requested.add(1).cast::<u32>().write(nanoseconds);
         ping(&raw const self.ping.0);
      }
   }
}

fn now() -> u64 {
   static START: OnceLock<Instant> = OnceLock::new();

   millis(START.get_or_init(Instant::now).elapsed())
}

unsafe fn on_draw(window: *const usize, requested: usize, second: usize, third: usize) -> usize {
   let draw = DRAW.function();
   let [state, _, status, ping, asked_at] = unsafe { window.cast::<[usize; 5]>().read() };
   if now() < FORCED_UNTIL.load(Acquire)
      && let Some(known) = KNOWN.get()
   {
      let forced = ptr::with_exposed_provenance_mut::<u8>(state + known.force_render);
      unsafe { forced.write(1) };
   }
   let [status, ping, requested_at] = [status, ping, asked_at].map(Counted);
   let shown = Window {
      status,
      ping,
      requested: requested_at,
   };
   shown.keep();
   unsafe { draw(window, requested, second, third) }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let Some(found) = located::WAYLAND_FRAME
      .get(ix)
      .or_warn("desktop redraw", "plugins are drawn with the next frame")
   else {
      return;
   };
   KNOWN.get_or_init(|| {
      Known {
         force_render: found.force_render,
         ping:         function_at(found.ping),
      }
   });
   if unsafe { DRAW.at_entry(image, found.frame, on_draw, "desktop redraw") } {
      log::info!("redraw: following Wayland frames at {:#x}", found.frame);
   }
}

pub fn force_redraw(_: usize) {
   const LONG_ENOUGH: Duration = Duration::from_millis(100);

   FORCED_UNTIL.store(now() + millis(LONG_ENOUGH), Release);
   ask_for_frames();
}

fn ask_for_frames() {
   let windows = locked(&WINDOWS).clone();
   if windows.is_empty() {
      redraw::invalidate_all();
      return;
   }
   let Some(known) = KNOWN.get() else {
      return;
   };
   for window in windows {
      window.request(known.ping);
   }
}
