use std::{
   collections::{
      BTreeMap,
      VecDeque,
   },
   mem::ManuallyDrop,
   ops::{
      Deref,
      DerefMut,
   },
   pin::pin,
   sync::{
      Arc,
      Condvar,
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
      Weak,
      atomic::{
         AtomicBool,
         AtomicU8,
         AtomicU64,
         AtomicUsize,
         Ordering,
      },
   },
   task::{
      Context,
      Poll,
      Wake,
      Waker,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use futures::channel::oneshot;
use wasmtime::{
   Engine,
   Store,
   UpdateDeadline,
   component::Accessor,
};

use crate::wasm::{
   Exports,
   Guest,
   Job,
   Plugin,
   Shared,
   host,
   lock,
};

const LOCK_WAIT: Duration = Duration::from_millis(20);
const BLOCKING_BUDGET: Duration = Duration::from_millis(100);
const BLOCKING_SLOW: Duration = Duration::from_millis(10);
const TICK: Duration = Duration::from_millis(1);
const ASYNC_BUDGET: Duration = Duration::from_secs(5);
const QUEUED: usize = 256;
const IN_FLIGHT: usize = 64;
const IO_PER_PLUGIN: usize = 8;
const IDLE: Duration = Duration::from_secs(30);

pub(crate) struct Live {
   pub(crate) store:    Store<Guest>,
   pub(crate) instance: Arc<Exports>,
}

pub struct Session {
   pub(crate) shared: Arc<Shared>,
   pub(crate) plugin: Weak<Plugin>,
   live:              Mutex<Option<Live>>,
   held:              Mutex<bool>,
   released:          Condvar,
   jobs:              Mutex<VecDeque<Job>>,
   in_flight:         AtomicUsize,
   scheduled:         AtomicBool,
   tidies:            AtomicBool,
}

impl Session {
   pub(crate) fn new(shared: Arc<Shared>, plugin: Weak<Plugin>) -> Self {
      Self {
         shared,
         plugin,
         live: Mutex::new(None),
         held: Mutex::new(false),
         released: Condvar::new(),
         jobs: Mutex::new(VecDeque::new()),
         in_flight: AtomicUsize::new(0),
         scheduled: AtomicBool::new(false),
         tidies: AtomicBool::new(false),
      }
   }

   pub(crate) fn start(&self, live: Live) {
      self.tidies.store(live.instance.stopping.is_some(), Ordering::Release);
      *lock(&self.live) = Some(live);
   }

   pub(crate) fn wants_to_tidy_up(&self) -> bool {
      self.tidies.load(Ordering::Acquire)
   }

   pub(crate) fn close(&self) {
      lock(&self.jobs).clear();
      let dead = lock(&self.live).take();
      drop(dead);
   }

   pub(crate) fn run(self: &Arc<Self>, job: Job) {
      {
         let mut jobs = lock(&self.jobs);
         if jobs.len() >= QUEUED {
            log::warn!(
               "[{}] {QUEUED} callbacks queued, dropped one",
               self.shared.name
            );
            return;
         }
         jobs.push_back(job);
      }
      self.schedule();
   }

   pub(crate) fn run_first(self: &Arc<Self>, job: Job) {
      self.run(job);
      if let Some(exec) = exec() {
         exec.hurry(self);
      }
   }

   fn schedule(self: &Arc<Self>) {
      if !self.scheduled.swap(true, Ordering::AcqRel)
         && let Some(exec) = exec()
      {
         exec.ready(Arc::clone(self));
      }
   }

   fn startable(&self) -> bool {
      !lock(&self.jobs).is_empty() && self.in_flight.load(Ordering::Acquire) < IN_FLIGHT
   }

   #[expect(
      clippy::significant_drop_tightening,
      reason = "`live` moves into `release`, which drops it"
   )]
   #[track_caller]
   pub(crate) fn blocking<R>(
      self: &Arc<Self>,
      call: impl AsyncFnOnce(&Accessor<Guest>, &Exports) -> wasmtime::Result<R>,
   ) -> Option<R> {
      let caller = std::panic::Location::caller();
      let host = host()?;
      let mut live = self.hold(Some(LOCK_WAIT))?;
      let pending = self.in_flight.load(Ordering::Acquire);
      let Live { store, instance } = live.as_mut()?;
      let instance = Arc::clone(instance);
      store.data_mut().blocking = true;
      arm(store, BLOCKING_BUDGET);
      host.clock.enter();
      let started = Instant::now();
      let (outcome, woken) = Caller::block_on(
         self,
         store.run_concurrent(async |accessor| call(accessor, &instance).await),
      );
      host.clock.leave();
      let took = started.elapsed();
      if took > BLOCKING_SLOW {
         log::warn!(
            "[{}] a blocking hook took {took:?} ({}:{}, {pending} running)",
            self.shared.name,
            caller.file().rsplit(['/', '\\']).next().unwrap_or_default(),
            caller.line()
         );
      }
      store.data_mut().blocking = false;
      let (value, failed) = match outcome {
         Ok(Ok(value)) => (Some(value), None),
         Ok(Err(err)) | Err(err) => (None, Some(err)),
      };
      self.release(live, failed);
      if woken || self.startable() {
         self.schedule();
      }
      value
   }

   fn hold(&self, wait: Option<Duration>) -> Option<Held<'_>> {
      let held = lock(&self.held);
      let mut held = match wait {
         Some(wait) => {
            let (held, _) = self
               .released
               .wait_timeout_while(held, wait, |held| *held)
               .unwrap_or_else(PoisonError::into_inner);
            if *held {
               log::warn!("[{}] busy past {wait:?}, hook skipped", self.shared.name);
               return None;
            }
            held
         },
         None => {
            self
               .released
               .wait_while(held, |held| *held)
               .unwrap_or_else(PoisonError::into_inner)
         },
      };
      *held = true;
      drop(held);
      Some(Held {
         session: self,
         live:    ManuallyDrop::new(lock(&self.live)),
      })
   }

   fn step(self: &Arc<Self>, clock: &Clock) {
      self.scheduled.store(false, Ordering::Release);
      let Some(mut live) = self.hold(None) else {
         return;
      };
      let failed = live.as_mut().and_then(|live| self.drive(live, clock));
      self.release(live, failed);
   }

   fn release(self: &Arc<Self>, mut live: Held<'_>, failed: Option<wasmtime::Error>) {
      let refused = live
         .as_mut()
         .and_then(|live| live.store.data_mut().refused.take());
      let dead = (failed.is_some() || refused.is_some())
         .then(|| live.take())
         .flatten();
      drop(live);
      drop(dead);
      if let Some(err) = failed {
         self.trapped(&err);
      } else if let Some(message) = refused
         && let Some(plugin) = self.plugin.upgrade()
      {
         plugin.failed_by(self, format!("init: {message}"));
      }
   }

   fn drive(self: &Arc<Self>, live: &mut Live, clock: &Clock) -> Option<wasmtime::Error> {
      let Live { store, instance } = live;
      while self.in_flight.load(Ordering::Acquire) < IN_FLIGHT {
         let Some(job) = lock(&self.jobs).pop_front() else {
            break;
         };
         let instance = Arc::clone(instance);
         let session = Arc::downgrade(self);
         let name = self.shared.name.clone();
         self.in_flight.fetch_add(1, Ordering::AcqRel);
         let spawned = store.spawn(
            async move |accessor: &Accessor<Guest>| {
               let outcome = job(accessor, instance).await;
               if let Some(session) = session.upgrade() {
                  session.in_flight.fetch_sub(1, Ordering::AcqRel);
               }
               if let Err(err) = &outcome {
                  log::error!("[{name}] {err:#}");
               }
               outcome
            },
         );
         if spawned.is_err() {
            self.in_flight.fetch_sub(1, Ordering::AcqRel);
         }
      }
      arm(store, ASYNC_BUDGET.saturating_sub(store.data().burst));
      let waker = Waker::from(Arc::new(Wakes(Arc::downgrade(self))));
      clock.enter();
      let polled = {
         let mut driven = pin!(store.run_concurrent(async |_| std::future::pending::<()>().await));
         driven.as_mut().poll(&mut Context::from_waker(&waker))
      };
      clock.leave();
      let guest = store.data_mut();
      guest.burst += thread_cpu().unwrap_or_default().saturating_sub(guest.cpu_at);
      match polled {
         Poll::Ready(Err(err)) => Some(err),
         Poll::Ready(Ok(())) | Poll::Pending => {
            if !self.scheduled.load(Ordering::Acquire) {
               store.data_mut().burst = Duration::ZERO;
            }
            if self.startable() {
               self.schedule();
            }
            None
         },
      }
   }

   fn trapped(self: &Arc<Self>, err: &wasmtime::Error) {
      if let Some(plugin) = self.plugin.upgrade() {
         plugin.trapped_in(self, err);
      }
   }
}

fn ticks(budget: Duration) -> u64 {
   u64::try_from(budget.as_millis() / TICK.as_millis()).unwrap_or(u64::MAX)
}

pub(crate) fn store(engine: &Engine, guest: Guest) -> Store<Guest> {
   let mut store = Store::new(engine, guest);
   store.limiter(|guest| guest as &mut dyn wasmtime::ResourceLimiter);
   store.epoch_deadline_callback(|state| {
      let guest = state.data();
      let left = thread_cpu()
         .map(|now| guest.allowed.saturating_sub(now.saturating_sub(guest.cpu_at)))
         .filter(|left| !left.is_zero());
      Ok(left.map_or(UpdateDeadline::Interrupt, |left| {
         UpdateDeadline::Continue(ticks(left).max(1))
      }))
   });
   store
}

pub(crate) fn arm(store: &mut Store<Guest>, allowed: Duration) {
   let guest = store.data_mut();
   guest.cpu_at = thread_cpu().unwrap_or_default();
   guest.allowed = allowed;
   store.set_epoch_deadline(ticks(allowed).max(1));
}

#[cfg(unix)]
fn thread_cpu() -> Option<Duration> {
   let mut spec = libc::timespec {
      tv_sec:  0,
      tv_nsec: 0,
   };
   if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut spec) } != 0 {
      return None;
   }
   Some(Duration::new(
      u64::try_from(spec.tv_sec).ok()?,
      u32::try_from(spec.tv_nsec).ok()?,
   ))
}

#[cfg(windows)]
fn thread_cpu() -> Option<Duration> {
   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetCurrentThread() -> isize;
      fn GetThreadTimes(
         thread: isize,
         created: *mut u64,
         exited: *mut u64,
         kernel: *mut u64,
         user: *mut u64,
      ) -> i32;
   }
   let (mut created, mut exited, mut kernel, mut user) = (0, 0, 0, 0);
   let ok = unsafe {
      GetThreadTimes(
         GetCurrentThread(),
         &raw mut created,
         &raw mut exited,
         &raw mut kernel,
         &raw mut user,
      )
   };
   (ok != 0).then(|| Duration::from_nanos((kernel + user).saturating_mul(100)))
}

struct Held<'session> {
   session: &'session Session,
   live:    ManuallyDrop<MutexGuard<'session, Option<Live>>>,
}

impl Deref for Held<'_> {
   type Target = Option<Live>;

   fn deref(&self) -> &Self::Target {
      &self.live
   }
}

impl DerefMut for Held<'_> {
   fn deref_mut(&mut self) -> &mut Self::Target {
      &mut self.live
   }
}

impl Drop for Held<'_> {
   fn drop(&mut self) {
      unsafe { ManuallyDrop::drop(&mut self.live) };
      *lock(&self.session.held) = false;
      self.session.released.notify_one();
   }
}

const POLLING: u8 = 0;
const WOKEN: u8 = 1;
const DONE: u8 = 2;

struct Caller {
   session: Weak<Session>,
   thread:  thread::Thread,
   state:   AtomicU8,
}

impl Caller {
   fn block_on<T>(session: &Arc<Session>, future: impl Future<Output = T>) -> (T, bool) {
      let caller = Arc::new(Self {
         session: Arc::downgrade(session),
         thread:  thread::current(),
         state:   AtomicU8::new(POLLING),
      });
      let waker = Waker::from(Arc::clone(&caller));
      let mut future = pin!(future);
      let mut woken = false;
      let output = loop {
         woken |= caller.state.swap(POLLING, Ordering::AcqRel) == WOKEN;
         if let Poll::Ready(output) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
            break output;
         }
         while caller.state.load(Ordering::Acquire) == POLLING {
            thread::park();
         }
      };
      (output, caller.state.swap(DONE, Ordering::AcqRel) == WOKEN || woken)
   }
}

impl Wake for Caller {
   fn wake(self: Arc<Self>) {
      self.wake_by_ref();
   }

   fn wake_by_ref(self: &Arc<Self>) {
      match self
         .state
         .compare_exchange(POLLING, WOKEN, Ordering::AcqRel, Ordering::Acquire)
      {
         Ok(_) | Err(WOKEN) => self.thread.unpark(),
         Err(_) => {
            if let Some(session) = self.session.upgrade() {
               session.schedule();
            }
         },
      }
   }
}

struct Wakes(Weak<Session>);

impl Wake for Wakes {
   fn wake(self: Arc<Self>) {
      self.wake_by_ref();
   }

   fn wake_by_ref(self: &Arc<Self>) {
      if let Some(session) = self.0.upgrade() {
         session.schedule();
      }
   }
}

pub(crate) struct Clock {
   running: Arc<AtomicUsize>,
   ticker:  thread::Thread,
}

impl Clock {
   pub(crate) fn start(engine: wasmtime::Engine) -> std::io::Result<Self> {
      let running = Arc::new(AtomicUsize::new(0));
      let counted = Arc::clone(&running);
      let ticker = thread::Builder::new()
         .name("velacord-wasm-epoch".to_owned())
         .spawn(move || {
            loop {
               if counted.load(Ordering::Acquire) == 0 {
                  thread::park();
                  continue;
               }
               thread::sleep(TICK);
               engine.increment_epoch();
            }
         })?;
      Ok(Self {
         running,
         ticker: ticker.thread().clone(),
      })
   }

   pub(crate) fn enter(&self) {
      if self.running.fetch_add(1, Ordering::AcqRel) == 0 {
         self.ticker.unpark();
      }
   }

   pub(crate) fn leave(&self) {
      self.running.fetch_sub(1, Ordering::AcqRel);
   }
}

enum Timer {
   Wake(oneshot::Sender<()>),
   Run(Box<dyn FnOnce() + Send>),
}

pub(crate) struct Exec {
   ready:  Mutex<VecDeque<Arc<Session>>>,
   timers: Mutex<BTreeMap<(Instant, u64), Timer>>,
   thread: thread::Thread,
   busy:   AtomicBool,
}

static WORK: AtomicU64 = AtomicU64::new(0);

static EXEC: OnceLock<Exec> = OnceLock::new();

pub(crate) fn exec() -> Option<&'static Exec> {
   EXEC.get()
}

pub(crate) fn start_exec() -> std::io::Result<()> {
   if EXEC.get().is_some() {
      return Ok(());
   }
   let spawned = thread::Builder::new()
      .name("velacord-wasm-exec".to_owned())
      .spawn(|| {
         let exec = loop {
            match EXEC.get() {
               Some(exec) => break exec,
               None => thread::park(),
            }
         };
         exec.serve();
      })?;
   let _ = EXEC.set(Exec {
      ready:  Mutex::new(VecDeque::new()),
      timers: Mutex::new(BTreeMap::new()),
      thread: spawned.thread().clone(),
      busy:   AtomicBool::new(true),
   });
   spawned.thread().unpark();
   Ok(())
}

impl Exec {
   fn ready(&self, session: Arc<Session>) {
      lock(&self.ready).push_back(session);
      self.thread.unpark();
   }

   fn hurry(&self, session: &Arc<Session>) {
      let mut ready = lock(&self.ready);
      if let Some(at) = ready.iter().position(|waiting| Arc::ptr_eq(waiting, session))
         && let Some(session) = ready.remove(at)
      {
         ready.push_front(session);
      }
   }

   pub(crate) fn after(&self, wait: Duration, run: Box<dyn FnOnce() + Send>) {
      self.add(wait, Timer::Run(run));
   }

   pub(crate) fn sleep(&self, wait: Duration) -> oneshot::Receiver<()> {
      let (tx, rx) = oneshot::channel();
      self.add(wait, Timer::Wake(tx));
      rx
   }

   fn add(&self, wait: Duration, timer: Timer) {
      static NEXT: AtomicU64 = AtomicU64::new(0);
      let at = Instant::now() + wait;
      lock(&self.timers).insert((at, NEXT.fetch_add(1, Ordering::Relaxed)), timer);
      self.thread.unpark();
   }

   fn serve(&self) -> ! {
      loop {
         self.busy.store(true, Ordering::Release);
         WORK.fetch_add(1, Ordering::AcqRel);
         let now = Instant::now();
         let (due, next) = {
            let mut timers = lock(&self.timers);
            let waiting = timers.split_off(&(now, u64::MAX));
            let due = std::mem::replace(&mut *timers, waiting);
            timers.retain(|_, timer| !matches!(timer, Timer::Wake(done) if done.is_canceled()));
            (due, timers.keys().next().map(|(at, _)| *at))
         };
         for timer in due.into_values() {
            match timer {
               Timer::Wake(done) => {
                  let _ = done.send(());
               },
               Timer::Run(run) => run(),
            }
         }
         let ready = lock(&self.ready).pop_front();
         if let Some(session) = ready {
            if let Some(host) = host() {
               session.step(&host.clock);
            }
            continue;
         }
         self.busy.store(false, Ordering::Release);
         match next {
            Some(at) => thread::park_timeout(at.saturating_duration_since(Instant::now())),
            None => thread::park(),
         }
      }
   }
}

fn settled() -> bool {
   let Some(exec) = exec() else {
      return true;
   };
   let before = WORK.load(Ordering::Acquire);
   let quiet = lock(&exec.ready).is_empty() && !exec.busy.load(Ordering::Acquire) && {
      let pool = lock(&POOL_STATE.work);
      pool.queue.is_empty() && pool.starting == 0 && pool.idle == pool.threads
   };
   quiet && WORK.load(Ordering::Acquire) == before
}

#[must_use]
pub fn settle(limit: Duration) -> bool {
   let deadline = Instant::now() + limit;
   loop {
      if settled() {
         return true;
      }
      if Instant::now() >= deadline {
         return false;
      }
      thread::sleep(Duration::from_micros(200));
   }
}

type Work = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub(crate) struct Io {
   running: usize,
   waiting: VecDeque<Work>,
}

struct Slot(Arc<Shared>);

impl Drop for Slot {
   fn drop(&mut self) {
      let next = {
         let mut io = lock(&self.0.io);
         let next = io.waiting.pop_front();
         if next.is_none() {
            io.running -= 1;
         }
         next
      };
      if let Some(next) = next {
         submit(next);
      }
   }
}

pub(crate) async fn off_thread<R: Send + 'static>(
   plugin: &Arc<Shared>,
   work: impl FnOnce() -> R + Send + 'static,
) -> Option<R> {
   let (tx, rx) = oneshot::channel();
   let slot = Slot(Arc::clone(plugin));
   let job: Work = Box::new(move || {
      if !tx.is_canceled() {
         let _ = tx.send(work());
      }
      drop(slot);
   });

   {
      let mut io = lock(&plugin.io);
      if io.running == IO_PER_PLUGIN {
         io.waiting.push_back(job);
      } else {
         io.running += 1;
         drop(io);
         submit(job);
      }
   }
   rx.await.ok()
}

pub(crate) fn detach(work: impl FnOnce() + Send + 'static) {
   submit(Box::new(work));
}

struct Pool {
   work:    Mutex<PoolState>,
   arrived: Condvar,
}

struct PoolState {
   queue:    VecDeque<Work>,
   idle:     usize,
   starting: usize,
   threads:  usize,
}

static POOL_STATE: Pool = Pool {
   work:    Mutex::new(PoolState {
      queue:    VecDeque::new(),
      idle:     0,
      starting: 0,
      threads:  0,
   }),
   arrived: Condvar::new(),
};

fn submit(job: Work) {
   let spawn = {
      let mut state = lock(&POOL_STATE.work);
      state.queue.push_back(job);
      let spawn = state.queue.len() > state.idle + state.starting;
      if spawn {
         state.starting += 1;
         state.threads += 1;
      }
      spawn
   };
   POOL_STATE.arrived.notify_one();
   if !spawn {
      return;
   }
   let Err(err) = thread::Builder::new()
      .name("velacord-wasm-io".to_owned())
      .spawn(serve_pool)
   else {
      return;
   };
   log::error!("wasm: no I/O thread: {err}");
   let stranded = {
      let mut state = lock(&POOL_STATE.work);
      state.starting -= 1;
      state.threads -= 1;
      if state.threads == 0 {
         std::mem::take(&mut state.queue)
      } else {
         VecDeque::new()
      }
   };
   drop(stranded);
}

fn serve_pool() {
   let mut started = false;
   while let Some(job) = next_job(&mut started) {
      WORK.fetch_add(1, Ordering::AcqRel);
      job();
   }
}

#[expect(
   clippy::significant_drop_tightening,
   reason = "the guard moves into the condvar wait and back"
)]
fn next_job(started: &mut bool) -> Option<Work> {
   let mut state = lock(&POOL_STATE.work);
   if !std::mem::replace(started, true) {
      state.starting -= 1;
   }
   state.idle += 1;
   let (mut state, _) = POOL_STATE
      .arrived
      .wait_timeout_while(state, IDLE, |state| state.queue.is_empty())
      .unwrap_or_else(PoisonError::into_inner);
   state.idle -= 1;
   let job = state.queue.pop_front();
   if job.is_none() {
      state.threads -= 1;
   }
   job
}
