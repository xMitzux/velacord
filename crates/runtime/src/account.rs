use std::{
   panic::{
      self,
      AssertUnwindSafe,
   },
   sync::{
      Mutex,
      atomic::{
         AtomicU64,
         AtomicUsize,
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

const BETWEEN_NUDGES: Duration = Duration::from_secs(1);
const LOOKS: u32 = 10;
const BETWEEN_LOOKS: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountInFront {
   NotReady,
   Untracked,
   User(u64),
}

struct Front(AtomicU64);

static FRONT: Front = Front(AtomicU64::new(0));
static ASKED: AtomicUsize = AtomicUsize::new(0);

impl Front {
   fn another(&self, seen: AccountInFront) -> Option<u64> {
      let AccountInFront::User(user) = seen else {
         return None;
      };
      let first = self
         .0
         .compare_exchange(0, user, Ordering::AcqRel, Ordering::Acquire);
      first.err().filter(|&front| front != user).map(|_| user)
   }

   fn follow(&self, look: impl Fn() -> AccountInFront, wait: impl Fn(), mut tell: impl FnMut(u64)) {
      while let Some(user) = self.another(look()) {
         let stays = |_| {
            wait();
            self.another(look()) == Some(user)
         };
         if (0..LOOKS).all(stays) {
            self.0.store(user, Ordering::Release);
            tell(user);
         }
      }
   }
}

fn on_screen() -> AccountInFront {
   crate::platform().map_or(AccountInFront::NotReady, Platform::account_in_front)
}

#[must_use]
pub fn person_signed_in() -> Option<u64> {
   let seen = on_screen();
   if let AccountInFront::User(user) = seen {
      if FRONT.another(seen).is_some() {
         wake_up_now();
      }
      return Some(user);
   }
   let files = crate::state()?.folder_for_files();
   crate::store::person_signed_in(&files)
}

pub fn nudge() {
   static LAST: Mutex<Option<Instant>> = Mutex::new(None);
   let Ok(mut last) = LAST.try_lock() else {
      return;
   };
   if last.is_none_or(|last| last.elapsed() >= BETWEEN_NUDGES) {
      *last = Some(Instant::now());
      drop(last);
      wake_up_now();
   }
}

pub fn wake_up_now() {
   if ASKED.fetch_add(1, Ordering::AcqRel) == 0 {
      crate::wasm::session::detach(answer);
   }
}

fn answer() {
   loop {
      let asked = ASKED.load(Ordering::Acquire);
      let follow = || FRONT.follow(on_screen, || thread::sleep(BETWEEN_LOOKS), tell);
      if panic::catch_unwind(AssertUnwindSafe(follow)).is_err() {
         log::error!("account: telling the plugins about another account failed");
      }
      let nobody_else = ASKED.compare_exchange(asked, 0, Ordering::AcqRel, Ordering::Acquire);
      if nobody_else.is_ok() {
         return;
      }
   }
}

fn tell(user: u64) {
   log::info!("you switched to another account");
   let Some(host) = crate::wasm::host() else {
      return;
   };
   host.other_account(user);
   crate::theme_in_use::tell();
}

#[cfg(test)]
mod tests {
   use std::cell::Cell;

   use super::*;

   fn told(seen: &[(AccountInFront, u32)]) -> Vec<u64> {
      let front = Front(AtomicU64::new(0));
      let mut told = Vec::new();
      let time = Cell::new(0);
      let look = || {
         let mut until = 0;
         let now = seen.iter().find(|(_, looks)| {
            until += looks;
            time.get() < until
         });
         now.or(seen.last()).unwrap().0
      };
      let end = seen.iter().map(|(_, looks)| looks).sum::<u32>() + 2 * LOOKS;
      while time.get() < end {
         front.follow(look, || time.set(time.get() + 1), |user| told.push(user));
         time.set(time.get() + 1);
      }
      told
   }

   const NOBODY: [u64; 0] = [];

   use AccountInFront::{
      NotReady,
      Untracked,
      User,
   };

   #[test]
   fn the_first_account_is_nothing_new() {
      assert_eq!(told(&[(User(1), 50)]), NOBODY);
      assert_eq!(
         told(&[(NotReady, 5), (Untracked, 5), (User(1), 50)]),
         NOBODY
      );
      assert_eq!(told(&[(User(1), 5), (NotReady, 50), (User(1), 50)]), NOBODY);
   }

   #[test]
   fn another_account_counts_once_it_stays() {
      assert_eq!(told(&[(User(1), 3), (User(2), 40)]), [2]);
      assert_eq!(
         told(&[(User(1), 3), (User(2), LOOKS / 2), (User(1), 40)]),
         NOBODY
      );
      assert_eq!(
         told(&[(User(1), 3), (User(2), 20), (User(1), 20), (User(3), 20)]),
         [2, 1, 3]
      );
   }

   #[test]
   fn a_doubtful_moment_starts_the_wait_again() {
      for doubt in [NotReady, Untracked, User(1), User(3)] {
         assert_eq!(
            told(&[
               (User(1), 3),
               (User(2), 6),
               (doubt, 2),
               (User(2), 6),
               (User(1), 9)
            ]),
            NOBODY
         );
         assert_eq!(
            told(&[(User(1), 3), (User(2), 6), (doubt, 2), (User(2), 30)]),
            [2]
         );
      }
      let flapping = (0..60)
         .map(|step| (User(1 + step % 2), 3))
         .collect::<Vec<_>>();
      assert_eq!(told(&[flapping, vec![(User(1), 30)]].concat()), NOBODY);
   }
}
