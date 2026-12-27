use std::{
   pin::pin,
   sync::{
      Arc,
      Mutex,
      Weak,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   task::{
      Context,
      Poll,
      Wake,
      Waker,
   },
   thread::{
      self,
      Thread,
   },
};

use super::Session;
use crate::wasm::lock;

pub(super) struct Rouser {
   session: Weak<Session>,
   parked:  Mutex<Option<Thread>>,
   roused:  AtomicBool,
}

impl Rouser {
   fn new(session: &Arc<Session>, parked: Option<Thread>) -> Arc<Self> {
      Arc::new(Self {
         session: Arc::downgrade(session),
         parked:  Mutex::new(parked),
         roused:  AtomicBool::new(false),
      })
   }

   pub(super) fn queueing(session: &Arc<Session>) -> Arc<Self> {
      Self::new(session, None)
   }
}

impl Wake for Rouser {
   fn wake(self: Arc<Self>) {
      self.wake_by_ref();
   }

   fn wake_by_ref(self: &Arc<Self>) {
      let parked = lock(&self.parked);
      if let Some(thread) = &*parked {
         self.roused.store(true, Ordering::Release);
         thread.unpark();
         return;
      }
      drop(parked);
      if let Some(session) = self.session.upgrade() {
         session.queue();
      }
   }
}

pub(super) fn finish<T>(session: &Arc<Session>, work: impl Future<Output = T>) -> (T, bool) {
   let rouser = Rouser::new(session, Some(thread::current()));
   let waker = Waker::from(Arc::clone(&rouser));
   let mut context = Context::from_waker(&waker);
   let mut work = pin!(work);
   let mut woken = false;
   let done = loop {
      if let Poll::Ready(done) = work.as_mut().poll(&mut context) {
         break done;
      }
      while !rouser.roused.swap(false, Ordering::AcqRel) {
         thread::park();
      }
      woken = true;
   };
   lock(&rouser.parked).take();
   (done, woken || rouser.roused.load(Ordering::Acquire))
}

#[cfg(test)]
mod tests {
   use std::time::Duration;

   use futures::channel::oneshot;

   use super::*;
   use crate::wasm::Shared;

   fn session() -> Arc<Session> {
      Arc::new(Session::new(
         Arc::new(Shared::for_tests("rouse")),
         Weak::new(),
      ))
   }

   #[test]
   fn work_that_waits_for_another_thread_finishes() {
      let (send, receive) = oneshot::channel();
      let sender = thread::spawn(move || {
         thread::sleep(Duration::from_millis(5));
         send.send(7).unwrap();
      });
      assert_eq!(finish(&session(), receive), (Ok(7), true));
      sender.join().unwrap();
      assert_eq!(finish(&session(), async { 1 }), (1, false));
   }

   #[test]
   fn only_a_waiting_thread_is_roused() {
      let session = session();
      let rouser = Rouser::new(&session, Some(thread::current()));
      let roused = || {
         rouser.wake_by_ref();
         rouser.roused.swap(false, Ordering::AcqRel)
      };
      assert!(roused() && roused());
      lock(&rouser.parked).take();
      assert!(!roused(), "the session is queued instead");
      Rouser::queueing(&session).wake();
   }
}
