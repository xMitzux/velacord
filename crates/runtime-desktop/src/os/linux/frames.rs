#[cfg(x86_desktop)] use std::cell::Cell;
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
      LazyIndex,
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

const COUNTED_VALUE: usize = 0x10;

static DRAW: Original<Draw> = Original::new();
static KNOWN: OnceLock<Known> = OnceLock::new();
static WINDOWS: Mutex<Vec<Window>> = Mutex::new(Vec::new());
static FORCED_UNTIL: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Window {
   status:    usize,
   ping:      usize,
   requested: usize,
}

struct Status(&'static AtomicU8);

impl Status {
   const DRAWING: u8 = 1;
   const DRAWING_THEN_AGAIN: u8 = 2;
   const REQUESTED: u8 = 5;
   const RESTING: u8 = 7;

   const unsafe fn of(window: Window) -> Self {
      let status = ptr::with_exposed_provenance_mut(window.status + COUNTED_VALUE);
      Self(unsafe { AtomicU8::from_ptr(status) })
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
         let count = ptr::with_exposed_provenance_mut(counted);
         unsafe { AtomicUsize::from_ptr(count) }.fetch_add(1, Relaxed);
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
      let requested = self.requested + COUNTED_VALUE;
      unsafe {
         libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now);
         ptr::with_exposed_provenance_mut::<i64>(requested).write(now.tv_sec);
         ptr::with_exposed_provenance_mut::<u32>(requested + 8)
            .write(now.tv_nsec.try_into().unwrap_or(0));
         ping(&raw const self.ping);
      }
   }
}

fn now() -> u64 {
   static START: OnceLock<Instant> = OnceLock::new();

   millis(START.get_or_init(Instant::now).elapsed())
}

#[cfg(x86_desktop)]
thread_local! {
   static ANOTHER: Cell<bool> = const { Cell::new(false) };
}

#[cfg(x86_desktop)]
pub fn frame_again() {
   ANOTHER.set(true);
}

#[cfg(x86_desktop)]
fn asking_for_another(window: Window, draw: impl FnOnce() -> usize) -> usize {
   let outer = ANOTHER.replace(false);
   let drawn = draw();
   if ANOTHER.replace(outer) {
      unsafe { Status::of(window) }.again();
   }
   drawn
}

#[cfg(not(x86_desktop))]
fn asking_for_another(_: Window, draw: impl FnOnce() -> usize) -> usize {
   draw()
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
   let shown = Window {
      status,
      ping,
      requested: asked_at,
   };
   shown.keep();
   asking_for_another(shown, || unsafe { draw(window, requested, second, third) })
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = match located::WAYLAND_FRAME.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop redraw: {err}, plugin UI waits for the next frame");
         return;
      },
   };
   KNOWN.get_or_init(|| {
      Known {
         force_render: found.force_render,
         ping:         function_at(found.ping),
      }
   });
   if unsafe { DRAW.at_entry(image, found.frame, on_draw, "desktop redraw") } {
      log::info!("desktop redraw: hooked Wayland frame @ {:#x}", found.frame);
   }
}

pub fn force_redraw(_: usize) {
   const LONG_ENOUGH: Duration = Duration::from_millis(100);

   FORCED_UNTIL.store(now() + millis(LONG_ENOUGH), Release);
   request_frames();
}

pub fn request_frames() {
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
