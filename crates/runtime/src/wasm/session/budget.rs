use std::time::Duration;

use wasmtime::{
   Engine,
   Store,
   UpdateDeadline,
};

use super::clock::{
   Clock,
   TICK,
};
use crate::wasm::Guest;

#[derive(Default)]
pub(crate) struct Budget {
   allowed: Duration,
   since:   Duration,
   burst:   Duration,
}

impl Budget {
   fn used(&self, now: Duration) -> Duration {
      now.saturating_sub(self.since)
   }

   fn left(&self, now: Duration) -> Option<Duration> {
      self
         .allowed
         .checked_sub(self.used(now))
         .filter(|left| !left.is_zero())
   }

   pub(super) const fn end_burst(&mut self) {
      self.burst = Duration::ZERO;
   }
}

fn ticks(time: Duration) -> u64 {
   let ticks = time.as_millis() / TICK.as_millis();
   u64::try_from(ticks).unwrap_or(u64::MAX).max(1)
}

pub(crate) fn store(engine: &Engine, guest: Guest) -> Store<Guest> {
   let mut store = Store::new(engine, guest);
   store.limiter(|guest| guest);
   store.epoch_deadline_callback(|context| {
      let left = thread_time().and_then(|now| context.data().budget.left(now));
      Ok(match left {
         Some(left) => UpdateDeadline::Continue(ticks(left)),
         None => UpdateDeadline::Interrupt,
      })
   });
   store
}

pub(crate) fn within<T>(
   store: &mut Store<Guest>,
   clock: &Clock,
   allowed: Duration,
   work: impl FnOnce(&mut Store<Guest>) -> T,
) -> T {
   let budget = &mut store.data_mut().budget;
   budget.allowed = allowed;
   budget.since = thread_time().unwrap_or_default();
   store.set_epoch_deadline(ticks(allowed));
   let _ticking = clock.run();
   work(store)
}

pub(super) fn burst<T>(
   store: &mut Store<Guest>,
   clock: &Clock,
   most: Duration,
   work: impl FnOnce(&mut Store<Guest>) -> T,
) -> T {
   let left = most.saturating_sub(store.data().budget.burst);
   let done = within(store, clock, left, work);
   let budget = &mut store.data_mut().budget;
   budget.burst += budget.used(thread_time().unwrap_or_default());
   done
}

#[cfg(windows)]
fn thread_time() -> Option<Duration> {
   #[link(name = "kernel32")]
   unsafe extern "system" {
      safe fn GetCurrentThread() -> isize;
      fn GetThreadTimes(
         thread: isize,
         began: &mut u64,
         ended: &mut u64,
         in_system: &mut u64,
         in_code: &mut u64,
      ) -> i32;
   }
   const UNIT: u64 = 100;
   let mut times = [0; 4];
   let [began, ended, in_system, in_code] = &mut times;
   let known = unsafe { GetThreadTimes(GetCurrentThread(), began, ended, in_system, in_code) != 0 };
   let [.., in_system, in_code] = times;
   known.then(|| Duration::from_nanos((in_system + in_code).saturating_mul(UNIT)))
}

#[cfg(unix)]
fn thread_time() -> Option<Duration> {
   let mut time = std::mem::MaybeUninit::<libc::timespec>::uninit();
   let time = unsafe {
      let failed = libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, time.as_mut_ptr()) != 0;
      (!failed).then(|| time.assume_init())
   }?;
   let seconds = u64::try_from(time.tv_sec).ok()?;
   Some(Duration::from_secs(seconds) + Duration::from_nanos(u64::try_from(time.tv_nsec).ok()?))
}

#[cfg(test)]
mod tests {
   use super::*;

   const fn ms(ms: u64) -> Duration {
      Duration::from_millis(ms)
   }

   #[test]
   fn a_budget_runs_out() {
      let mut budget = Budget {
         allowed: ms(100),
         since:   ms(1_000),
         burst:   Duration::ZERO,
      };
      assert_eq!(budget.left(ms(1_040)), Some(ms(60)));
      assert_eq!(budget.left(ms(1_100)), None);
      assert_eq!(budget.left(ms(5_000)), None);
      budget.allowed = Duration::ZERO;
      assert_eq!(budget.left(ms(1_000)), None);
   }

   #[test]
   fn ticks_never_reach_zero() {
      assert_eq!(
         (ticks(Duration::ZERO), ticks(ms(1)), ticks(ms(250))),
         (1, 1, 250)
      );
   }

   #[test]
   fn working_threads_use_time() {
      let before = thread_time().unwrap();
      let began = std::time::Instant::now();
      let mut sum = 0_u64;
      while began.elapsed() < ms(80) {
         sum = std::hint::black_box(sum.wrapping_add(1));
      }
      assert!(thread_time().unwrap() > before);
   }
}
