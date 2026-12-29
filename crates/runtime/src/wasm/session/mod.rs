mod budget;
mod clock;
mod exec;
mod pool;
mod rouse;
mod seat;

use std::{
   collections::VecDeque,
   panic::Location,
   pin::{
      Pin,
      pin,
   },
   sync::{
      Arc,
      Mutex,
      Weak,
      atomic::{
         AtomicBool,
         AtomicUsize,
         Ordering,
      },
   },
   task::{
      Context,
      Poll,
   },
   time::{
      Duration,
      Instant,
   },
};

pub(crate) use budget::{
   Budget,
   arm,
   store,
};
pub(crate) use clock::Clock;
pub use exec::settle;
pub(crate) use exec::{
   exec,
   start_exec,
};
pub(crate) use pool::{
   Io,
   aside,
   detach,
};
use rouse::Rouser;
use seat::{
   Seat,
   Turn,
};
use wasmtime::{
   Store,
   component::Accessor,
};

use super::{
   Exports,
   Guest,
   Shared,
   host,
   host::Plugin,
   lock,
};

const HOOK_WAITS: Duration = Duration::from_millis(20);
const HOOK_MAY_TAKE: Duration = Duration::from_millis(100);
const HOOK_IS_SLOW: Duration = Duration::from_millis(10);
const BURST_MAY_TAKE: Duration = Duration::from_secs(5);
const MOST_WAITING: usize = 256;
const MOST_RUNNING: usize = 64;

type Running<'call> = Pin<Box<dyn Future<Output = wasmtime::Result<()>> + Send + 'call>>;

pub(crate) type Job =
   Box<dyn for<'call> FnOnce(&'call Accessor<Guest>, Arc<Exports>) -> Running<'call> + Send>;

pub(crate) struct Live {
   pub(crate) store:   Store<Guest>,
   pub(crate) exports: Arc<Exports>,
}

pub struct Session {
   pub(crate) shared: Arc<Shared>,
   plugin:            Weak<Plugin>,
   seat:              Seat<Live>,
   waiting:           Mutex<VecDeque<Job>>,
   running:           AtomicUsize,
   queued:            AtomicBool,
   tidies_up:         AtomicBool,
}

impl Session {
   pub(crate) fn new(shared: Arc<Shared>, plugin: Weak<Plugin>) -> Self {
      Self {
         shared,
         plugin,
         seat: Seat::default(),
         waiting: Mutex::default(),
         running: AtomicUsize::new(0),
         queued: AtomicBool::new(false),
         tidies_up: AtomicBool::new(false),
      }
   }

   pub(crate) fn start(&self, live: Live) {
      self
         .tidies_up
         .store(live.exports.stop.is_some(), Ordering::Release);
      self.seat.put(live);
   }

   pub(crate) fn wants_to_tidy_up(&self) -> bool {
      self.tidies_up.load(Ordering::Acquire)
   }

   pub(crate) fn close(&self) {
      lock(&self.waiting).clear();
      let last = self.seat.turn().and_then(Turn::end);
      drop(last);
   }

   pub(crate) fn run(self: &Arc<Self>, job: Job) {
      let mut waiting = lock(&self.waiting);
      if waiting.len() == MOST_WAITING {
         drop(waiting);
         log::warn!(
            "[{}] {MOST_WAITING} callbacks queued, dropped one",
            self.shared.name
         );
         return;
      }
      waiting.push_back(job);
      drop(waiting);
      self.queue();
   }

   pub(crate) fn run_first(self: &Arc<Self>, job: Job) {
      self.run(job);
      if let Some(exec) = exec() {
         exec.hurry(self);
      }
   }

   fn queue(self: &Arc<Self>) {
      let queued = self.queued.swap(true, Ordering::AcqRel);
      if let Some(exec) = exec().filter(|_| !queued) {
         exec.ready(Arc::clone(self));
      }
   }

   fn can_start_more(&self) -> bool {
      self.running.load(Ordering::Acquire) < MOST_RUNNING && !lock(&self.waiting).is_empty()
   }

   #[track_caller]
   pub(crate) fn blocking<Answer>(
      self: &Arc<Self>,
      call: impl AsyncFnOnce(&Accessor<Guest>, &Exports) -> wasmtime::Result<Answer>,
   ) -> Option<Answer> {
      let hook = Location::caller();
      let host = host::host()?;
      let mut turn = match self.seat.turn_within(HOOK_WAITS) {
         Ok(turn) => turn?,
         Err(seat::Busy) => {
            log::warn!(
               "[{}] busy past {HOOK_WAITS:?}, hook skipped",
               self.shared.name
            );
            return None;
         },
      };
      let running = self.running.load(Ordering::Acquire);
      let live = &mut *turn;
      let exports = Arc::clone(&live.exports);
      live.store.data_mut().blocking = true;
      arm(&mut live.store, HOOK_MAY_TAKE);
      let began = Instant::now();
      let ticking = host.clock().run();
      let called = live
         .store
         .run_concurrent(async |accessor| call(accessor, &exports).await);
      let (outcome, woken) = rouse::finish(self, called);
      drop(ticking);
      let took = began.elapsed();
      if took > HOOK_IS_SLOW {
         let file = hook.file().rsplit(['/', '\\']).next().unwrap_or_default();
         let (name, line) = (&self.shared.name, hook.line());
         log::warn!("[{name}] a blocking hook took {took:?} ({file}:{line}, {running} running)");
      }
      live.store.data_mut().blocking = false;
      let outcome = outcome.flatten();
      let (value, trap) = match outcome {
         Ok(value) => (Some(value), None),
         Err(trap) => (None, Some(trap)),
      };
      self.end(turn, trap);
      if woken || self.can_start_more() {
         self.queue();
      }
      value
   }

   fn step(self: &Arc<Self>, clock: &Clock) {
      self.queued.store(false, Ordering::Release);
      if let Some(mut turn) = self.seat.turn() {
         let trap = self.go_on(&mut turn, clock);
         self.end(turn, trap);
      }
   }

   fn end(self: &Arc<Self>, mut turn: Turn<'_, Live>, trap: Option<wasmtime::Error>) {
      let refused = turn.store.data_mut().refused.take();
      if trap.is_none() && refused.is_none() {
         return;
      }
      drop(turn.end());
      let Some(plugin) = self.plugin.upgrade() else {
         return;
      };
      match (trap, refused) {
         (Some(trap), _) => plugin.trapped_in(self, &trap),
         (None, Some(why)) => plugin.failed_by(self, format!("init: {why}")),
         (None, None) => {},
      }
   }

   fn start_jobs(self: &Arc<Self>, live: &mut Live) {
      while self.running.load(Ordering::Acquire) < MOST_RUNNING {
         let Some(job) = lock(&self.waiting).pop_front() else {
            return;
         };
         self.running.fetch_add(1, Ordering::AcqRel);
         let (session, exports) = (Arc::downgrade(self), Arc::clone(&live.exports));
         let name = self.shared.name.clone();
         let started = live.store.spawn(async move |accessor: &Accessor<Guest>| {
            let outcome = job(accessor, exports).await;
            if let Some(session) = session.upgrade() {
               session.running.fetch_sub(1, Ordering::AcqRel);
            }
            outcome.inspect_err(|err| log::error!("[{name}] {err:#}"))
         });
         if let Err(err) = started {
            log::debug!("[{}] a callback did not start: {err:#}", self.shared.name);
            self.running.fetch_sub(1, Ordering::AcqRel);
         }
      }
   }

   fn go_on(self: &Arc<Self>, live: &mut Live, clock: &Clock) -> Option<wasmtime::Error> {
      self.start_jobs(live);
      let store = &mut live.store;
      let left = BURST_MAY_TAKE.saturating_sub(store.data().budget.burst());
      arm(store, left);
      let waker = Rouser::queueing(self).into();
      let polled = {
         let _ticking = clock.run();
         let everything = store.run_concurrent(async |_| std::future::pending::<()>().await);
         pin!(everything).poll(&mut Context::from_waker(&waker))
      };
      store.data_mut().budget.count_burst();
      if let Poll::Ready(Err(trap)) = polled {
         return Some(trap);
      }
      if !self.queued.load(Ordering::Acquire) {
         store.data_mut().budget.end_burst();
      }
      if self.can_start_more() {
         self.queue();
      }
      None
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_plugin_that_hangs_does_not_collect_calls_forever() {
      let session = Arc::new(Session::new(
         Arc::new(Shared::for_tests("full")),
         Weak::new(),
      ));
      for _ in 0..MOST_WAITING + 9 {
         session.run(Box::new(|_, _| Box::pin(async { Ok(()) })));
      }
      assert!(lock(&session.waiting).len() <= MOST_WAITING);
      session.close();
      assert!(!session.can_start_more());
   }
}
