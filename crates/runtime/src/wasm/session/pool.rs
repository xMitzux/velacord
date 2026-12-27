use std::{
   collections::VecDeque,
   panic::{
      AssertUnwindSafe,
      catch_unwind,
   },
   sync::{
      Arc,
      Condvar,
      Mutex,
      PoisonError,
   },
   thread,
   time::Duration,
};

use futures::channel::oneshot;

use super::exec::note_work;
use crate::wasm::{
   Shared,
   lock,
};

const AT_ONCE_PER_PLUGIN: usize = 8;
const GIVES_UP_AFTER: Duration = Duration::from_secs(30);

type Task = Box<dyn FnOnce() + Send>;

struct Crew {
   tasks:   VecDeque<Task>,
   workers: usize,
   free:    usize,
}

struct Pool {
   crew: Mutex<Crew>,
   more: Condvar,
}

static POOL: Pool = Pool {
   crew: Mutex::new(Crew {
      tasks:   VecDeque::new(),
      workers: 0,
      free:    0,
   }),
   more: Condvar::new(),
};

impl Pool {
   fn give(&'static self, task: Task) {
      note_work();
      let mut crew = lock(&self.crew);
      crew.tasks.push_back(task);
      if crew.tasks.len() <= crew.free {
         drop(crew);
         self.more.notify_one();
         return;
      }
      crew.workers += 1;
      crew.free += 1;
      drop(crew);
      let hired = thread::Builder::new()
         .name("velacord-wasm-io".to_owned())
         .spawn(|| self.work());
      if let Err(err) = hired {
         log::error!("wasm: no I/O thread: {err}");
         drop(self.lose_worker());
      }
   }

   fn lose_worker(&self) -> VecDeque<Task> {
      let mut crew = lock(&self.crew);
      crew.workers -= 1;
      crew.free -= 1;
      if crew.workers == 0 {
         std::mem::take(&mut crew.tasks)
      } else {
         VecDeque::new()
      }
   }

   fn work(&self) {
      let mut crew = lock(&self.crew);
      loop {
         let waited = self
            .more
            .wait_timeout_while(crew, GIVES_UP_AFTER, |crew| crew.tasks.is_empty());
         (crew, _) = waited.unwrap_or_else(PoisonError::into_inner);
         crew.free -= 1;
         let Some(task) = crew.tasks.pop_front() else {
            crew.workers -= 1;
            return;
         };
         drop(crew);
         if catch_unwind(AssertUnwindSafe(task)).is_err() {
            log::error!("wasm: background work for a plugin failed");
         }
         crew = lock(&self.crew);
         crew.free += 1;
      }
   }
}

pub(super) fn quiet() -> bool {
   let crew = lock(&POOL.crew);
   crew.tasks.is_empty() && crew.free == crew.workers
}

pub(crate) fn detach(work: impl FnOnce() + Send + 'static) {
   POOL.give(Box::new(work));
}

#[derive(Default)]
pub(crate) struct Io {
   running: usize,
   waiting: VecDeque<Task>,
}

struct Lane(Arc<Shared>);

impl Lane {
   fn take(plugin: &Arc<Shared>, work: impl FnOnce() + Send + 'static) {
      let lane = Self(Arc::clone(plugin));
      let task = Box::new(move || {
         work();
         drop(lane);
      });
      let mut io = lock(&plugin.io);
      if io.running < AT_ONCE_PER_PLUGIN {
         io.running += 1;
         drop(io);
         POOL.give(task);
      } else {
         io.waiting.push_back(task);
      }
   }
}

impl Drop for Lane {
   fn drop(&mut self) {
      let mut io = lock(&self.0.io);
      let next = io.waiting.pop_front();
      if next.is_none() {
         io.running -= 1;
      }
      drop(io);
      if let Some(next) = next {
         POOL.give(next);
      }
   }
}

pub(crate) async fn off_thread<R: Send + 'static>(
   plugin: &Arc<Shared>,
   work: impl FnOnce() -> R + Send + 'static,
) -> Option<R> {
   let (answer, answered) = oneshot::channel();
   Lane::take(plugin, move || {
      if !answer.is_canceled() && answer.send(work()).is_err() {
         log::debug!("wasm: nobody waits for that work any more");
      }
   });
   answered.await.ok()
}

#[cfg(test)]
mod tests {
   use std::sync::{
      Barrier,
      atomic::{
         AtomicUsize,
         Ordering,
      },
      mpsc,
   };

   use futures::executor::block_on;

   use super::*;

   #[test]
   fn a_plugin_runs_only_a_few_tasks_at_once_but_all_of_them() {
      let plugin = Arc::new(Shared::for_tests("pool"));
      let (now, most) = (Arc::<AtomicUsize>::default(), Arc::<AtomicUsize>::default());
      let asked = (0..40).map(|number| {
         let (now, most) = (Arc::clone(&now), Arc::clone(&most));
         off_thread(&plugin, move || {
            most.fetch_max(now.fetch_add(1, Ordering::AcqRel) + 1, Ordering::AcqRel);
            thread::sleep(Duration::from_millis(3));
            now.fetch_sub(1, Ordering::AcqRel);
            number
         })
      });
      let answers = block_on(futures::future::join_all(asked));
      assert_eq!(answers, (0..40).map(Some).collect::<Vec<_>>());
      assert!((2..=AT_ONCE_PER_PLUGIN).contains(&most.load(Ordering::Acquire)));
      while lock(&plugin.io).running > 0 {
         thread::sleep(Duration::from_millis(1));
      }
   }

   #[test]
   fn a_task_that_panics_frees_its_place() {
      let plugin = Arc::new(Shared::for_tests("panic"));
      for _ in 0..AT_ONCE_PER_PLUGIN * 2 {
         let answer = block_on(off_thread(&plugin, || -> u8 {
            std::panic::resume_unwind(Box::new(()))
         }));
         assert_eq!(answer, None);
      }
      assert_eq!(block_on(off_thread(&plugin, || 5)), Some(5));
   }

   #[test]
   fn waiting_tasks_do_not_hold_up_new_ones() {
      let gate = Arc::new(Barrier::new(2));
      let held = Arc::clone(&gate);
      detach(move || {
         held.wait();
      });
      let (done, finished) = mpsc::channel();
      detach(move || done.send(()).unwrap());
      finished.recv_timeout(Duration::from_secs(20)).unwrap();
      gate.wait();
   }
}
