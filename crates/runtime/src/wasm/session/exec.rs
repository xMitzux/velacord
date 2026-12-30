use std::{
   collections::{
      BTreeMap,
      VecDeque,
   },
   io,
   sync::{
      Arc,
      Condvar,
      Mutex,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use futures::channel::oneshot;

use super::{
   Session,
   pool,
};
use crate::wasm::{
   host,
   lock,
};

enum Alarm {
   Ring(oneshot::Sender<()>),
   Call(Box<dyn FnOnce() + Send>),
}

impl Alarm {
   fn is_off(&self) -> bool {
      matches!(self, Self::Ring(sleeper) if sleeper.is_canceled())
   }

   fn go_off(self) {
      match self {
         Self::Call(call) => call(),
         Self::Ring(sleeper) => {
            if sleeper.send(()).is_err() {
               log::debug!("wasm: a sleeping plugin is gone");
            }
         },
      }
   }
}

const FEW: usize = 64;

struct Agenda {
   ready:   VecDeque<Arc<Session>>,
   alarms:  BTreeMap<(Instant, u64), Alarm>,
   added:   u64,
   tidy_at: usize,
   resting: bool,
}

enum Next {
   Alarm(Alarm),
   Session(Arc<Session>),
   Rest(Option<Duration>),
}

impl Agenda {
   const fn new() -> Self {
      Self {
         ready:   VecDeque::new(),
         alarms:  BTreeMap::new(),
         added:   0,
         tidy_at: FEW,
         resting: false,
      }
   }

   fn set(&mut self, at: Instant, alarm: Alarm) {
      if self.alarms.len() >= self.tidy_at {
         self.alarms.retain(|_, alarm| !alarm.is_off());
         self.tidy_at = FEW.max(self.alarms.len() * 2);
      }
      self.added += 1;
      self.alarms.insert((at, self.added), alarm);
   }

   fn next(&mut self, now: Instant) -> Next {
      let first = self.alarms.first_entry();
      let wait = match first {
         Some(alarm) if alarm.key().0 <= now => return Next::Alarm(alarm.remove()),
         Some(alarm) => Some(alarm.key().0 - now),
         None => None,
      };
      self
         .ready
         .pop_front()
         .map_or(Next::Rest(wait), Next::Session)
   }
}

pub(crate) struct Exec {
   agenda:  Mutex<Agenda>,
   changed: Condvar,
}

static EXEC: Exec = Exec {
   agenda:  Mutex::new(Agenda::new()),
   changed: Condvar::new(),
};
static RUNS: AtomicBool = AtomicBool::new(false);
static WORK: AtomicU64 = AtomicU64::new(0);

pub(super) fn note_work() {
   WORK.fetch_add(1, Ordering::AcqRel);
}

pub(crate) fn exec() -> Option<&'static Exec> {
   RUNS.load(Ordering::Acquire).then_some(&EXEC)
}

pub(crate) fn begin_login() -> io::Result<()> {
   if RUNS.swap(true, Ordering::AcqRel) {
      return Ok(());
   }
   let thread = thread::Builder::new().name("velacord-wasm-exec".to_owned());
   thread
      .spawn(|| EXEC.serve())
      .map(drop)
      .inspect_err(|_| RUNS.store(false, Ordering::Release))
}

impl Exec {
   fn change(&self, change: impl FnOnce(&mut Agenda)) {
      note_work();
      change(&mut lock(&self.agenda));
      self.changed.notify_one();
   }

   pub(super) fn ready(&self, session: Arc<Session>) {
      self.change(|agenda| agenda.ready.push_back(session));
   }

   pub(super) fn hurry(&self, session: &Arc<Session>) {
      let mut agenda = lock(&self.agenda);
      let at = agenda
         .ready
         .iter()
         .position(|waiting| Arc::ptr_eq(waiting, session));
      if let Some(session) = at.and_then(|at| agenda.ready.remove(at)) {
         agenda.ready.push_front(session);
      }
   }

   pub(crate) fn after(&self, wait: Duration, call: Box<dyn FnOnce() + Send>) {
      let at = Instant::now() + wait;
      self.change(|agenda| agenda.set(at, Alarm::Call(call)));
   }

   pub(crate) fn sleep(&self, wait: Duration) -> oneshot::Receiver<()> {
      let (ring, rung) = oneshot::channel();
      let at = Instant::now() + wait;
      self.change(|agenda| agenda.set(at, Alarm::Ring(ring)));
      rung
   }

   fn serve(&self) -> ! {
      let mut agenda = lock(&self.agenda);
      loop {
         agenda.resting = false;
         let next = agenda.next(Instant::now());
         if let Next::Rest(wait) = next {
            agenda.resting = true;
            agenda = match wait {
               Some(wait) => {
                  let woken = self.changed.wait_timeout(agenda, wait);
                  woken.unwrap_or_else(PoisonError::into_inner).0
               },
               None => {
                  self
                     .changed
                     .wait(agenda)
                     .unwrap_or_else(PoisonError::into_inner)
               },
            };
            continue;
         }
         drop(agenda);
         note_work();
         match next {
            Next::Alarm(alarm) => alarm.go_off(),
            Next::Session(session) => {
               if let Some(host) = host() {
                  session.step(host.clock());
               }
            },
            Next::Rest(_) => {},
         }
         agenda = lock(&self.agenda);
      }
   }

   fn quiet(&self) -> bool {
      let agenda = lock(&self.agenda);
      agenda.resting && agenda.ready.is_empty()
   }
}

fn settled() -> bool {
   let before = WORK.load(Ordering::Acquire);
   exec().is_none_or(|exec| exec.quiet() && pool::quiet() && WORK.load(Ordering::Acquire) == before)
}

const LOOKS_AGAIN: Duration = Duration::from_micros(200);

#[must_use]
pub fn settle(limit: Duration) -> bool {
   let began = Instant::now();
   while !settled() {
      if began.elapsed() >= limit {
         return false;
      }
      thread::sleep(LOOKS_AGAIN);
   }
   true
}

#[cfg(test)]
mod tests {
   use std::sync::mpsc;

   use futures::executor::block_on;

   use super::*;

   fn alarm(name: u8, rung: &mpsc::Sender<u8>) -> Alarm {
      let rung = rung.clone();
      Alarm::Call(Box::new(move || rung.send(name).unwrap()))
   }

   #[test]
   fn alarms_go_off_in_time_order() {
      let (ring, rung) = mpsc::channel();
      let (now, mut agenda) = (Instant::now(), Agenda::new());
      let ms = Duration::from_millis;
      for (name, wait) in [(3, 30), (1, 10), (2, 10), (4, 90)] {
         agenda.set(now + ms(wait), alarm(name, &ring));
      }
      assert!(matches!(agenda.next(now), Next::Rest(Some(wait)) if wait == ms(10)));
      while let Next::Alarm(alarm) = agenda.next(now + ms(50)) {
         alarm.go_off();
      }
      assert_eq!(rung.try_iter().collect::<Vec<_>>(), [1, 2, 3]);
      assert!(matches!(agenda.next(now + ms(50)), Next::Rest(Some(wait)) if wait == ms(40)));
   }

   #[test]
   fn forgotten_sleepers_do_not_pile_up() {
      let mut agenda = Agenda::new();
      let later = Instant::now() + Duration::from_hours(1);
      let (awake, _still_there) = oneshot::channel();
      agenda.set(later, Alarm::Ring(awake));
      for _ in 0..10_000 {
         agenda.set(later, Alarm::Ring(oneshot::channel().0));
         assert!(agenda.alarms.len() <= FEW + 1);
      }
      agenda.alarms.retain(|_, alarm| !alarm.is_off());
      assert_eq!(agenda.alarms.len(), 1);
   }

   #[test]
   fn sleepers_are_woken() {
      begin_login().unwrap();
      let began = Instant::now();
      block_on(exec().unwrap().sleep(Duration::from_millis(15))).unwrap();
      assert!(began.elapsed() >= Duration::from_millis(15));
   }
}
