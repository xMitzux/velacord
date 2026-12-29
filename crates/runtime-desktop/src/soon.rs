use std::{
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
      mpsc::{
         self,
         Receiver,
         Sender,
      },
   },
   thread,
};

use crate::detour::guarded;

pub struct Soon {
   thread: &'static str,
   work:   fn(),
   asked:  AtomicBool,
   wake:   OnceLock<Option<Sender<()>>>,
}

impl Soon {
   pub const fn new(thread: &'static str, work: fn()) -> Self {
      Self {
         thread,
         work,
         asked: AtomicBool::new(false),
         wake: OnceLock::new(),
      }
   }

   pub fn ask(&'static self) -> bool {
      if self.asked.swap(true, Ordering::AcqRel) {
         return true;
      }
      let wake = self.wake.get_or_init(|| self.start());
      let is_woken = wake.as_ref().is_some_and(|wake| wake.send(()).is_ok());
      if !is_woken {
         self.asked.store(false, Ordering::Release);
      }
      is_woken
   }

   fn start(&'static self) -> Option<Sender<()>> {
      worker(self.thread, |()| {
         self.asked.store(false, Ordering::Release);
         (self.work)();
      })
   }
}

#[cfg(x86_desktop)]
pub struct Queue {
   thread: &'static str,
   work:   fn(u64, &Receiver<u64>),
   asks:   OnceLock<Option<Sender<u64>>>,
}

#[cfg(x86_desktop)]
impl Queue {
   pub const fn new(thread: &'static str, work: fn(u64, &Receiver<u64>)) -> Self {
      Self {
         thread,
         work,
         asks: OnceLock::new(),
      }
   }

   fn asks(&self) -> Option<&Sender<u64>> {
      let start = || draining(self.thread, self.work);
      self.asks.get_or_init(start).as_ref()
   }

   pub fn is_running(&self) -> bool {
      self.asks().is_some()
   }

   pub fn send(&self, id: u64) -> bool {
      self.asks().is_some_and(|asks| asks.send(id).is_ok())
   }
}

pub fn worker<T: Send + 'static>(
   thread: &str,
   mut work: impl FnMut(T) + Send + 'static,
) -> Option<Sender<T>> {
   draining(thread, move |asked, _| work(asked))
}

fn draining<T: Send + 'static>(
   thread: &str,
   mut work: impl FnMut(T, &Receiver<T>) + Send + 'static,
) -> Option<Sender<T>> {
   let (asks, waiting) = mpsc::channel();
   let work = move || {
      while let Ok(asked) = waiting.recv() {
         guarded(|| work(asked, &waiting));
      }
   };
   let started = thread::Builder::new().name(thread.to_owned()).spawn(work);
   started
      .inspect_err(|err| log::warn!("{thread}: {err}"))
      .is_ok()
      .then_some(asks)
}

#[cfg(test)]
mod tests {
   use std::{
      sync::{
         Mutex,
         atomic::AtomicU32,
      },
      time::{
         Duration,
         Instant,
      },
   };

   use super::*;
   use crate::switches::locked;

   fn until(done: impl Fn() -> bool) -> bool {
      let start = Instant::now();
      while !done() {
         if start.elapsed() > Duration::from_secs(10) {
            return false;
         }
         thread::sleep(Duration::from_millis(1));
      }
      true
   }

   #[test]
   fn many_wishes_at_once_are_one_piece_of_work() {
      static DONE: AtomicU32 = AtomicU32::new(0);
      static BUSY: Mutex<()> = Mutex::new(());
      static SOON: Soon = Soon::new("test-soon", || {
         drop(locked(&BUSY));
         DONE.fetch_add(1, Ordering::AcqRel);
      });

      let busy = locked(&BUSY);
      assert!(SOON.ask());
      assert!(until(|| !SOON.asked.load(Ordering::Acquire)));
      for _ in 0..10 {
         assert!(SOON.ask());
      }
      drop(busy);
      assert!(until(|| DONE.load(Ordering::Acquire) == 2));
      thread::sleep(Duration::from_millis(20));
      assert_eq!(DONE.load(Ordering::Acquire), 2);
   }

   #[test]
   fn a_panic_does_not_end_the_thread() {
      static DONE: AtomicU32 = AtomicU32::new(0);
      static SOON: Soon = Soon::new("test-panic", || {
         assert!(DONE.fetch_add(1, Ordering::AcqRel) > 0, "on purpose");
      });

      assert!(SOON.ask());
      assert!(until(|| DONE.load(Ordering::Acquire) == 1));
      assert!(SOON.ask());
      assert!(until(|| DONE.load(Ordering::Acquire) == 2));
   }
}
