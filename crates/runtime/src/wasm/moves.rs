use std::{
   sync::{
      Mutex,
      PoisonError,
   },
   time::Duration,
};

use futures::{
   channel::oneshot,
   future::{
      Either,
      select,
   },
};

use super::session::exec;

const SETTLE: Duration = Duration::from_millis(16);

static WAITING: Mutex<Waiting> = Mutex::new(Waiting(Vec::new()));

struct Waiting(Vec<oneshot::Sender<()>>);

impl Waiting {
   fn join(&mut self) -> oneshot::Receiver<()> {
      self.0.retain(|waiting| !waiting.is_canceled());
      let (tx, rx) = oneshot::channel();
      self.0.push(tx);
      rx
   }

   fn wake(&mut self) {
      for waiting in self.0.drain(..) {
         let _ = waiting.send(());
      }
   }
}

pub fn moved() {
   WAITING
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .wake();
}

pub(crate) async fn next(most: Duration) {
   let Some(exec) = exec() else {
      return;
   };
   let moved = WAITING
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .join();
   if let Either::Left(_) = select(moved, exec.sleep(most)).await {
      let _ = exec.sleep(SETTLE).await;
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn everyone_waiting_is_woken_once() {
      let mut waiting = Waiting(Vec::new());
      let (mut first, mut second) = (waiting.join(), waiting.join());
      assert_eq!(first.try_recv(), Ok(None));
      waiting.wake();
      assert_eq!(first.try_recv(), Ok(Some(())));
      assert_eq!(second.try_recv(), Ok(Some(())));
      assert!(waiting.0.is_empty());
   }

   #[test]
   fn a_plugin_that_stopped_waiting_is_forgotten() {
      let mut waiting = Waiting(Vec::new());
      drop(waiting.join());
      let _kept = waiting.join();
      assert_eq!(waiting.0.len(), 1);
   }
}
