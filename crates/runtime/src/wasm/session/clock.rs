use std::{
   io,
   sync::{
      Arc,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
   thread::{
      self,
      Thread,
   },
   time::Duration,
};

use wasmtime::Engine;

pub(super) const TICK: Duration = Duration::from_millis(1);

pub(crate) struct Clock {
   users: Arc<AtomicUsize>,
   hand:  Thread,
}

pub(crate) struct Ticking<'clock>(&'clock AtomicUsize);

impl Drop for Ticking<'_> {
   fn drop(&mut self) {
      self.0.fetch_sub(1, Ordering::AcqRel);
   }
}

impl Clock {
   pub(crate) fn start(engine: Engine) -> io::Result<Self> {
      Self::ticking(move || engine.increment_epoch())
   }

   fn ticking(tick: impl Fn() + Send + 'static) -> io::Result<Self> {
      let users = Arc::<AtomicUsize>::default();
      let needed = Arc::clone(&users);
      let hand = thread::Builder::new()
         .name("velacord-wasm-epoch".to_owned())
         .spawn(move || {
            loop {
               while needed.load(Ordering::Acquire) > 0 {
                  thread::sleep(TICK);
                  tick();
               }
               thread::park();
            }
         })?;
      Ok(Self {
         users,
         hand: hand.thread().clone(),
      })
   }

   pub(crate) fn run(&self) -> Ticking<'_> {
      if self.users.fetch_add(1, Ordering::AcqRel) == 0 {
         self.hand.unpark();
      }
      Ticking(&self.users)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_clock_only_ticks_while_someone_needs_it() {
      let ticks = Arc::<AtomicUsize>::default();
      let counted = Arc::clone(&ticks);
      let tick = move || {
         counted.fetch_add(1, Ordering::AcqRel);
      };
      let clock = Clock::ticking(tick).unwrap();
      let count = || ticks.load(Ordering::Acquire);
      thread::sleep(TICK * 20);
      assert_eq!(count(), 0);
      for _ in 0..2 {
         let before = count();
         let (first, second) = (clock.run(), clock.run());
         drop(first);
         while count() < before + 3 {
            thread::sleep(TICK);
         }
         drop(second);
         thread::sleep(TICK * 40);
         let stopped = count();
         thread::sleep(TICK * 40);
         assert_eq!(count(), stopped);
      }
   }
}
