mod budget;
mod call;
mod clock;
mod exec;
mod pool;
mod rouse;
mod seat;

use std::{
   collections::VecDeque,
   panic::Location,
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
   },
   time::{
      Duration,
      Instant,
   },
};

pub(crate) use budget::{
   Budget,
   store,
   within,
};
pub(crate) use call::{
   Call,
   Picked,
};
pub(crate) use clock::Clock;
pub use exec::settle;
pub(crate) use exec::{
   begin_login,
   exec,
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
const WAITING_LIMIT: usize = 256;
const MOST_RUNNING: usize = 64;

pub(crate) struct Live {
   pub(crate) store:   Store<Guest>,
   pub(crate) exports: Arc<Exports>,
}

pub struct Session {
   pub(crate) shared: Arc<Shared>,
   plugin:            Weak<Plugin>,
   seat:              Seat<Live>,
   waiting:           Mutex<VecDeque<Call>>,
   running:           Arc<()>,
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
         running: Arc::default(),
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

   pub(crate) fn run(self: &Arc<Self>, call: Call) {
      let mut waiting = lock(&self.waiting);
      let has_room = waiting.len() < WAITING_LIMIT;
      if has_room {
         waiting.push_back(call);
      }
      drop(waiting);
      if has_room {
         self.queue();
      } else {
         let name = &self.shared.name;
         log::warn!("[{name}] {WAITING_LIMIT} calls are waiting, one is left out");
      }
   }

   pub(crate) fn run_first(self: &Arc<Self>, call: Call) {
      self.run(call);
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

   fn has_a_free_place(&self) -> bool {
      Arc::strong_count(&self.running) <= MOST_RUNNING
   }

   fn can_start_more(&self) -> bool {
      self.has_a_free_place() && !lock(&self.waiting).is_empty()
   }

   fn next_call(&self) -> Option<Call> {
      let next = || lock(&self.waiting).pop_front();
      self.has_a_free_place().then(next).flatten()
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
               "[{}] still busy after {HOOK_WAITS:?}, so it's not asked",
               self.shared.name
            );
            return None;
         },
      };
      let running = Arc::strong_count(&self.running) - 1;
      let live = &mut *turn;
      let exports = Arc::clone(&live.exports);
      live.store.data_mut().blocking = true;
      let began = Instant::now();
      let (outcome, woken) = within(&mut live.store, host.clock(), HOOK_MAY_TAKE, |store| {
         let called = store.run_concurrent(async |accessor| call(accessor, &exports).await);
         rouse::finish(self, called)
      });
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
         (Some(trap), _) => plugin.stopped_inside(self, &trap),
         (None, Some(why)) => plugin.broke_because(self, format!("init: {why}")),
         (None, None) => {},
      }
   }

   fn start_calls(&self, live: &mut Live) {
      while let Some(call) = self.next_call() {
         let (exports, shared) = (Arc::clone(&live.exports), Arc::clone(&self.shared));
         let place = Arc::clone(&self.running);
         let started = live.store.spawn(async move |accessor: &Accessor<Guest>| {
            let outcome = call.make(accessor, exports).await;
            drop(place);
            outcome.inspect_err(|err| log::error!("[{}] {err:#}", shared.name))
         });
         if let Err(err) = started {
            log::debug!("[{}] a call can't start: {err:#}", self.shared.name);
         }
      }
   }

   fn go_on(self: &Arc<Self>, live: &mut Live, clock: &Clock) -> Option<wasmtime::Error> {
      self.start_calls(live);
      let waker = Rouser::queueing(self).into();
      let polled = budget::burst(&mut live.store, clock, BURST_MAY_TAKE, |store| {
         let everything = store.run_concurrent(async |_| std::future::pending::<()>().await);
         pin!(everything).poll(&mut Context::from_waker(&waker))
      });
      if let Poll::Ready(Err(trap)) = polled {
         return Some(trap);
      }
      if !self.queued.load(Ordering::Acquire) {
         live.store.data_mut().budget.end_burst();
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
      for _ in 0..WAITING_LIMIT + 9 {
         session.run(Call::Account(1));
      }
      assert!(lock(&session.waiting).len() <= WAITING_LIMIT);
      session.close();
      assert!(!session.can_start_more());
   }
}
