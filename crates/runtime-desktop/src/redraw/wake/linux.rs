use std::{
   ffi::c_void,
   fs::File,
   io::{
      Read as _,
      Write as _,
   },
   os::fd::{
      AsRawFd as _,
      FromRawFd as _,
      OwnedFd,
      RawFd,
   },
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::gpui::LinuxEventLoop;

use super::{
   APP,
   WAKE,
   app::App,
   on_wake,
};
use crate::{
   detour::Original,
   located::{
      self,
      LazyIndex,
   },
};

type Dispatch =
   unsafe extern "C" fn(*mut c_void, *const c_void, u64, u32, *mut c_void) -> *mut c_void;

static DISPATCH: Original<Dispatch> = Original::new();
static PLACES: OnceLock<LinuxEventLoop> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let places = match located::LINUX_EVENT_LOOP.get(ix) {
      Ok(places) => places,
      Err(err) => {
         log::warn!("targeted GPUI redraw: {err}");
         return;
      },
   };
   let place = places.dispatch;
   PLACES.get_or_init(|| places);
   unsafe { DISPATCH.at_entry(image, place, on_dispatch, "calloop redraw wake") };
}

unsafe extern "C" fn on_dispatch(
   out: *mut c_void,
   events: *const c_void,
   seconds: u64,
   nanoseconds: u32,
   state: *mut c_void,
) -> *mut c_void {
   let is_ours = APP.get().is_some_and(App::is_on_this_thread);
   if is_ours && WAKE.get().is_none() {
      let watched = PLACES
         .get()
         .and_then(|places| unsafe { Wake::watched_by(events, places) });
      if let Some(wake) = watched {
         WAKE.get_or_init(|| wake);
      }
   }
   let dispatched =
      unsafe { (DISPATCH.function())(out, events, seconds, nanoseconds, state) };
   if is_ours && WAKE.get().is_some_and(Wake::rang) {
      on_wake();
   }
   dispatched
}

pub struct Wake {
   bell:  File,
   timer: File,
}

fn opened(number: RawFd) -> Option<OwnedFd> {
   (number >= 0).then(|| unsafe { OwnedFd::from_raw_fd(number) })
}

unsafe fn poller(events: *const c_void, places: &LinuxEventLoop) -> Option<RawFd> {
   let next = |from: *const c_void, at: usize| {
      if from.is_null() {
         return ptr::null();
      }
      unsafe { from.byte_add(at).cast::<*const c_void>().read() }
   };
   let [inner, poller, number] = places.epoll;
   let poller = next(next(events, inner), poller);
   if poller.is_null() {
      return None;
   }
   let number = unsafe { poller.byte_add(number).cast::<RawFd>().read() };
   (number >= 0).then_some(number)
}

impl Wake {
   unsafe fn watched_by(events: *const c_void, places: &LinuxEventLoop) -> Option<Self> {
      let poller = unsafe { poller(events, places) }?;
      let bell = opened(unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) })?;
      let flags = libc::TFD_NONBLOCK | libc::TFD_CLOEXEC;
      let timer = opened(unsafe { libc::timerfd_create(libc::CLOCK_MONOTONIC, flags) })?;
      let is_watched = [&bell, &timer].into_iter().all(|watched| {
         let mut wish = libc::epoll_event {
            events: libc::EPOLLIN.cast_unsigned(),
            u64:    u64::MAX,
         };
         let watched = watched.as_raw_fd();
         unsafe { libc::epoll_ctl(poller, libc::EPOLL_CTL_ADD, watched, &raw mut wish) == 0 }
      });
      is_watched.then(|| {
         Self {
            bell:  bell.into(),
            timer: timer.into(),
         }
      })
   }

   fn rang(&self) -> bool {
      let rang = |mut file: &File| file.read_exact(&mut [0; 8]).is_ok();
      let (bell, timer) = (rang(&self.bell), rang(&self.timer));
      bell || timer
   }

   pub fn post(&self) -> bool {
      (&self.bell).write_all(&1_u64.to_ne_bytes()).is_ok()
   }

   pub fn later(&self) -> bool {
      const PAUSE_IN_NS: libc::c_long = 10_000_000;

      let after = |tv_nsec| libc::timespec { tv_sec: 0, tv_nsec };
      let once = libc::itimerspec {
         it_interval: after(0),
         it_value:    after(PAUSE_IN_NS),
      };
      let timer = self.timer.as_raw_fd();
      unsafe { libc::timerfd_settime(timer, 0, &raw const once, ptr::null_mut()) == 0 }
   }
}
