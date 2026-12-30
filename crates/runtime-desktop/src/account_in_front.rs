use std::{
   sync::{
      Mutex,
      Once,
      OnceLock,
      atomic::{
         AtomicU64,
         AtomicUsize,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   account,
   store,
};
use phoenix_sigs::locate::account_in_front::{
   SessionInFront,
   session_in_front,
};

use crate::{
   client_commands::holds_user,
   detour::{
      function_at,
      guarded,
   },
   host::{
      WORD,
      peek,
   },
   located::{
      self,
      LazyMap,
   },
   switches::locked,
};

type SessionOf = unsafe extern "C" fn(usize, usize) -> usize;
type Arguments = [usize; 8];

const MOST_CLIENTS: usize = 64;
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(5);

static SESSION: OnceLock<Result<Session, String>> = OnceLock::new();
static USER: AtomicU64 = AtomicU64::new(0);
static CLIENT: AtomicUsize = AtomicUsize::new(0);
static CLIENTS: Mutex<Vec<Client>> = Mutex::new(Vec::new());

struct Session {
   of:      SessionOf,
   window:  usize,
   app:     usize,
   clients: Vec<isize>,
}

struct Client {
   place: usize,
   user:  Option<u64>,
   seen:  Instant,
}

pub fn install(ix: &LazyMap<'_>, render: usize, args: usize) {
   match located::get("account_in_front::session", || {
      session_in_front(ix, render, args)
   }) {
      Ok(found) => settle(Session::new(found)),
      Err(err) => {
         settle(Err(format!(
            "the on-screen account was not located ({err})"
         )));
      },
   }
}

fn settle(session: Result<Session, String>) {
   if SESSION.set(session).is_err() {
      log::debug!("front account: looked for twice");
   }
}

impl Session {
   fn new(found: SessionInFront) -> Result<Self, String> {
      let arguments = 0..size_of::<Arguments>() / WORD;
      let usable = arguments.contains(&found.window) && arguments.contains(&found.app);
      if !usable || found.reads.is_empty() {
         return Err("the located session accessor reads nothing usable".to_owned());
      }
      log::info!(
         "front account: session accessor @ {:#x} (window field {:#x}), checks {:?}",
         found.accessor,
         found.field,
         found.reads
      );
      Ok(Self {
         of:      function_at(found.accessor),
         window:  found.window,
         app:     found.app,
         clients: found.reads,
      })
   }

   fn look(&self, args: &Arguments) {
      let (window, app) = (args[self.window], args[self.app]);
      if window == 0 || app == 0 {
         return;
      }
      let session = unsafe { (self.of)(window, app) };
      if session == 0 {
         return;
      }
      let clients = self.clients.iter().filter_map(|&at| {
         let [client] = peek(session.wrapping_add_signed(at))?;
         Some((client, person_in(client)?))
      });
      let Some((client, user)) = agreed(clients) else {
         return;
      };
      CLIENT.store(client, Ordering::Release);
      if USER.swap(user, Ordering::AcqRel) != user {
         log::info!("front account: account {user} is on screen");
         account::wake_up_now();
      }
   }
}

fn agreed(mut clients: impl Iterator<Item = (usize, u64)>) -> Option<(usize, u64)> {
   let first = clients.next()?;
   clients.all(|(_, user)| user == first.1).then_some(first)
}

fn person_in(client: usize) -> Option<u64> {
   if client == 0 || !client.is_multiple_of(WORD) {
      return None;
   }
   let known = |known: &&Client| known.place == client;
   let since = |known: &Client| (known.user, known.seen.elapsed());
   let known = locked(&CLIENTS).iter().find(known).map(since);
   match known {
      Some((None, ago)) if ago < TRY_AGAIN_AFTER => return None,
      Some((Some(user), _)) if holds_user(client, user) => return Some(user),
      _ => {},
   }
   let accounts = store::accounts(&phoenix_runtime::state()?.folder_for_files());
   let user = only(
      accounts
         .into_iter()
         .filter(|&user| holds_user(client, user)),
   );
   remember(&mut locked(&CLIENTS), client, user);
   user
}

fn only(mut users: impl Iterator<Item = u64>) -> Option<u64> {
   users.next().filter(|_| users.next().is_none())
}

fn remember(clients: &mut Vec<Client>, place: usize, user: Option<u64>) {
   clients.retain(|known| known.place != place);
   if clients.len() == MOST_CLIENTS {
      clients.remove(0);
   }
   clients.push(Client {
      place,
      user,
      seen: Instant::now(),
   });
}

pub fn observe(args: &Arguments) {
   if let Some(Ok(session)) = SESSION.get()
      && guarded(|| session.look(args)).is_none()
   {
      log::debug!("front account: looking at the account on screen panicked");
   }
}

pub fn note_fallback() {
   static TOLD: Once = Once::new();

   let why = match SESSION.get() {
      Some(Ok(_)) => return,
      Some(Err(why)) => why,
      None => "the user panel is not hooked",
   };
   TOLD.call_once(|| {
      log::warn!("front account: {why}, so Velacord falls back to desktop.main_account");
   });
}

pub fn user() -> Option<u64> {
   Some(USER.load(Ordering::Acquire)).filter(|&user| user != 0)
}

pub fn client() -> Option<usize> {
   Some(CLIENT.load(Ordering::Acquire)).filter(|&client| client != 0)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn every_client_has_to_belong_to_the_same_user() {
      let agreed = |clients: &[(usize, u64)]| agreed(clients.iter().copied());
      assert_eq!(agreed(&[(0x40, 7)]), Some((0x40, 7)));
      assert_eq!(agreed(&[(0x40, 7), (0x80, 7)]), Some((0x40, 7)));
      assert_eq!(agreed(&[(0x40, 7), (0x80, 8)]), None);
      assert_eq!(agreed(&[]), None);
   }

   #[test]
   fn a_client_of_two_users_belongs_to_nobody() {
      assert_eq!(only([7].into_iter()), Some(7));
      assert_eq!(only([7, 8].into_iter()), None);
      assert_eq!(only([].into_iter()), None);
   }

   #[test]
   fn the_oldest_client_is_forgotten_first() {
      let mut clients = Vec::new();
      for place in 1..=MOST_CLIENTS {
         remember(&mut clients, place, None);
      }
      remember(&mut clients, 1, Some(7));
      assert_eq!(clients.len(), MOST_CLIENTS);
      remember(&mut clients, 100, None);
      assert_eq!(clients.len(), MOST_CLIENTS);
      assert_eq!((clients[0].place, clients[62].user), (3, Some(7)));
   }

   #[test]
   fn a_session_needs_arguments_that_exist() {
      let found = |window, reads: &[isize]| {
         SessionInFront {
            accessor: 1,
            field: 0,
            window,
            app: 7,
            reads: reads.to_vec(),
         }
      };
      assert!(Session::new(found(0, &[8])).is_ok());
      assert!(Session::new(found(8, &[8])).is_err());
      assert!(Session::new(found(0, &[])).is_err());
   }
}
