use std::{
   collections::VecDeque,
   sync::{
      LazyLock,
      Mutex,
      MutexGuard,
      PoisonError,
      atomic::{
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

use crate::Platform;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrontAccount {
   User(u64),
   NotReady,
   Untracked,
}

const GAP: Duration = Duration::from_secs(1);
const SETTLE: Duration = Duration::from_secs(1);

#[derive(Debug, Default)]
struct State {
   front:     Option<u64>,
   candidate: Option<(u64, u64)>,
   switched:  VecDeque<u64>,
   check:     bool,
   running:   bool,
}

impl State {
   const fn new() -> Self {
      Self {
         front:     None,
         candidate: None,
         switched:  VecDeque::new(),
         check:     false,
         running:   false,
      }
   }

   fn read(&mut self, reading: FrontAccount, now: u64) -> bool {
      let FrontAccount::User(user) = reading else {
         self.candidate = None;
         return false;
      };
      match self.front {
         None => {
            self.front = Some(user);
            self.candidate = None;
            false
         },
         Some(front) if front == user => {
            self.candidate = None;
            false
         },
         Some(_) => {
            match self.candidate {
               Some((seen, since)) if seen == user => {
                  if now.saturating_sub(since) < millis(SETTLE) {
                     return true;
                  }
                  self.front = Some(user);
                  self.candidate = None;
                  self.switched.push_back(user);
                  false
               },
               _ => {
                  self.candidate = Some((user, now));
                  true
               },
            }
         },
      }
   }

   fn next(&mut self) -> Option<Job> {
      if std::mem::take(&mut self.check) {
         Some(Job::Check)
      } else if let Some(user) = self.switched.pop_front() {
         Some(Job::Tell(user))
      } else {
         self.running = false;
         None
      }
   }
}

static STATE: Mutex<State> = Mutex::new(State::new());
static ORIGIN: LazyLock<Instant> = LazyLock::new(Instant::now);
static LAST_NUDGE: AtomicU64 = AtomicU64::new(0);

fn state() -> MutexGuard<'static, State> {
   STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn millis(duration: Duration) -> u64 {
   u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn now() -> u64 {
   millis(ORIGIN.elapsed()).saturating_add(1)
}

fn front_account() -> FrontAccount {
   crate::platform().map_or(FrontAccount::NotReady, Platform::front_account)
}

#[must_use]
pub fn current_user() -> Option<u64> {
   let reading = front_account();
   if let FrontAccount::User(user) = reading {
      wake(|state| {
         if state.read(reading, now()) {
            state.check = true;
         }
      });
      return Some(user);
   }
   crate::store::current_user(&crate::state()?.files_dir())
}

pub fn nudge() {
   let now = now();
   let last = LAST_NUDGE.load(Ordering::Relaxed);
   if !due(last, now) {
      return;
   }
   if LAST_NUDGE
      .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
      .is_ok()
   {
      nudge_now();
   }
}

pub fn nudge_now() {
   wake(|state| state.check = true);
}

fn due(last: u64, now: u64) -> bool {
   last == 0 || now.saturating_sub(last) >= millis(GAP)
}

fn wake(change: impl FnOnce(&mut State)) {
   let start = {
      let mut state = state();
      change(&mut state);
      let pending = state.check || !state.switched.is_empty();
      pending && !std::mem::replace(&mut state.running, true)
   };
   if start {
      let running = Running { armed: true };
      crate::wasm::session::detach(move || work(running));
   }
}

struct Running {
   armed: bool,
}

impl Drop for Running {
   fn drop(&mut self) {
      if self.armed {
         state().running = false;
      }
   }
}

#[derive(Debug, PartialEq, Eq)]
enum Job {
   Check,
   Tell(u64),
}

fn work(mut running: Running) {
   loop {
      let Some(job) = state().next() else {
         running.armed = false;
         return;
      };
      match job {
         Job::Check => {
            let settling = state().read(front_account(), now());
            if settling {
               thread::sleep(SETTLE);
               state().check = true;
            }
         },
         Job::Tell(user) => tell(user),
      }
   }
}

fn tell(user: u64) {
   log::info!("account: another signed-in account came to the front");
   if let Some(host) = crate::wasm::host() {
      host.account_switched(user);
   }
   if let Some(engine) = crate::engine() {
      engine.account_switched(user);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const SETTLED: u64 = 1000;

   fn user(id: u64) -> FrontAccount {
      FrontAccount::User(id)
   }

   fn run(readings: &[(FrontAccount, u64)]) -> Vec<u64> {
      let mut state = State::new();
      for &(reading, at) in readings {
         state.read(reading, at);
      }
      state.switched.drain(..).collect()
   }

   #[test]
   fn the_first_account_is_no_switch() {
      assert_eq!(run(&[(user(1), 1)]), Vec::<u64>::new());
      let startup = [
         (FrontAccount::NotReady, 1),
         (FrontAccount::Untracked, 2),
         (user(1), 3),
         (user(1), 3 + SETTLED),
      ];
      assert_eq!(run(&startup), Vec::<u64>::new());
   }

   #[test]
   fn a_new_account_counts_once_it_stayed_in_front() {
      assert_eq!(
         run(&[(user(1), 1), (user(2), 10), (user(2), 500)]),
         Vec::<u64>::new()
      );
      let held = [
         (user(1), 1),
         (user(2), 10),
         (user(2), 500),
         (user(2), 10 + SETTLED),
         (user(2), 20 + SETTLED),
         (user(2), 30 + 5 * SETTLED),
      ];
      assert_eq!(run(&held), [2]);
   }

   #[test]
   fn sources_that_disagree_never_switch() {
      let flapping = (0..20)
         .map(|step| (user(1 + step % 2), 1 + step * SETTLED))
         .collect::<Vec<_>>();
      assert_eq!(run(&flapping), Vec::<u64>::new());
   }

   #[test]
   fn not_knowing_in_between_breaks_the_run() {
      for unknown in [FrontAccount::NotReady, FrontAccount::Untracked] {
         let broken = [
            (user(1), 1),
            (user(2), 10),
            (unknown, 20),
            (user(2), 10 + SETTLED),
         ];
         assert_eq!(run(&broken), Vec::<u64>::new());
         let resumed = [
            (user(1), 1),
            (user(2), 10),
            (unknown, 20),
            (user(2), 10 + SETTLED),
            (user(2), 10 + 2 * SETTLED),
         ];
         assert_eq!(run(&resumed), [2]);
      }
      let gaps = [
         (user(1), 1),
         (FrontAccount::NotReady, 10),
         (user(1), 20 + SETTLED),
      ];
      assert_eq!(run(&gaps), Vec::<u64>::new());
   }

   #[test]
   fn switching_back_and_forth_tells_each_settled_one_in_order() {
      let switches = [
         (user(1), 1),
         (user(2), 10),
         (user(2), 10 + SETTLED),
         (user(1), 20 + SETTLED),
         (user(1), 20 + 2 * SETTLED),
         (user(3), 30 + 2 * SETTLED),
         (user(3), 30 + 3 * SETTLED),
      ];
      assert_eq!(run(&switches), [2, 1, 3]);
   }

   #[test]
   fn reading_returns_whether_to_read_again() {
      let mut state = State::new();
      assert!(!state.read(user(1), 1));
      assert!(state.read(user(2), 10));
      assert!(state.read(user(2), 20));
      assert!(!state.read(user(2), 10 + SETTLED));
      assert!(!state.read(user(2), 20 + SETTLED));
   }

   #[test]
   fn the_worker_checks_then_tells_each_switch_and_stops() {
      let mut state = State::new();
      state.read(user(1), 1);
      state.read(user(2), 10);
      state.read(user(2), 10 + SETTLED);
      state.running = true;
      state.check = true;
      assert_eq!(state.next(), Some(Job::Check));
      assert_eq!(state.next(), Some(Job::Tell(2)));
      assert_eq!(state.next(), None);
      assert!(!state.running);
   }

   #[test]
   fn nudges_wait_out_the_gap() {
      let gap = millis(GAP);
      assert!(due(0, 1));
      assert!(!due(1, gap));
      assert!(due(1, gap + 1));
   }
}
