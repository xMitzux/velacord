use std::{
   panic::{
      self,
      AssertUnwindSafe,
   },
   sync::{
      Mutex,
      Once,
      OnceLock,
      PoisonError,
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

use phoenix_sigs::locate::front_account::FrontSession;

type AccessorFn = unsafe extern "C" fn(usize, usize) -> usize;

struct Located {
   accessor: AccessorFn,
   window:   usize,
   app:      usize,
   reads:    Vec<isize>,
}

static LOCATED: OnceLock<Located> = OnceLock::new();
static MISSING: OnceLock<String> = OnceLock::new();
static FRONT: AtomicU64 = AtomicU64::new(0);
static CLIENT: AtomicUsize = AtomicUsize::new(0);
static OWNERS: Mutex<Vec<(usize, u64, Instant)>> = Mutex::new(Vec::new());
const MOST_OWNERS: usize = 64;
const RETRY: Duration = Duration::from_secs(5);

pub fn install(ix: &crate::located::LazyIndex<'_>, render: usize, args: usize) {
   let found = crate::located::get("front_account::session", || {
      phoenix_sigs::locate::front_account::front_session(ix, render, args)
   });
   match found {
      Ok(found) => use_found(found),
      Err(err) => missing(format!("the on-screen account was not located ({err})")),
   }
}

fn use_found(found: FrontSession) {
   if found.reads.is_empty() || found.window >= 8 || found.app >= 8 {
      missing("the located session accessor reads nothing usable".to_owned());
      return;
   }
   log::info!(
      "front account: session accessor @ {:#x} (window field {:#x}), checks {:?}",
      found.accessor,
      found.field,
      found.reads
   );
   let _ = LOCATED.set(Located {
      accessor: unsafe { std::mem::transmute::<usize, AccessorFn>(found.accessor) },
      window:   found.window,
      app:      found.app,
      reads:    found.reads,
   });
}

pub fn missing(why: String) {
   let _ = MISSING.set(why);
}

pub fn note_fallback() {
   static TOLD: Once = Once::new();
   if LOCATED.get().is_some() {
      return;
   }
   TOLD.call_once(|| {
      let why = MISSING
         .get()
         .map_or("the user panel is not hooked", String::as_str);
      log::warn!("front account: {why}, so Velacord falls back to desktop.main_account");
   });
}

#[must_use]
pub fn user() -> Option<u64> {
   match FRONT.load(Ordering::Acquire) {
      0 => None,
      user => Some(user),
   }
}

#[must_use]
pub fn client() -> Option<usize> {
   match CLIENT.load(Ordering::Acquire) {
      0 => None,
      arc => Some(arc),
   }
}

pub fn observe(args: &[usize; 8]) {
   let Some(located) = LOCATED.get() else {
      return;
   };
   let _ = panic::catch_unwind(AssertUnwindSafe(|| observe_with(located, args)));
}

fn observe_with(located: &Located, args: &[usize; 8]) {
   let (window, app) = (args[located.window], args[located.app]);
   if window == 0 || app == 0 {
      return;
   }
   let session = unsafe { (located.accessor)(window, app) };
   if session == 0 {
      return;
   }
   let owners = located
      .reads
      .iter()
      .filter_map(|&at| read_word(session.wrapping_add_signed(at)))
      .filter_map(|arc| owner_of(arc).map(|user| (arc, user)))
      .collect::<Vec<_>>();
   let Some((arc, user)) = single(&owners) else {
      return;
   };
   CLIENT.store(arc, Ordering::Release);
   if FRONT.swap(user, Ordering::AcqRel) != user {
      log::info!("front account: account {user} is on screen");
      phoenix_runtime::account::nudge_now();
   }
}

fn single(owners: &[(usize, u64)]) -> Option<(usize, u64)> {
   let (first, rest) = owners.split_first()?;
   rest
      .iter()
      .all(|other| other.1 == first.1)
      .then_some(*first)
}

fn read_word(at: usize) -> Option<usize> {
   let bytes = phoenix_hook::x86::read_memory(at, 8)?;
   Some(usize::from_le_bytes(bytes.get(..8)?.try_into().ok()?))
}

fn owner_of(arc: usize) -> Option<u64> {
   if arc == 0 || !arc.is_multiple_of(8) {
      return None;
   }
   let now = Instant::now();
   let known = OWNERS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .find(|&&(seen, user, at)| seen == arc && (user != 0 || now.duration_since(at) < RETRY))
      .map(|&(_, user, _)| user);
   match known {
      Some(0) => return None,
      Some(user) if crate::client_commands::holds_user(arc, user) => return Some(user),
      _ => {},
   }
   let files = phoenix_runtime::state()?.files_dir();
   let holders = phoenix_runtime::store::accounts(&files)
      .into_iter()
      .filter(|&user| crate::client_commands::holds_user(arc, user))
      .collect::<Vec<_>>();
   let user = match holders[..] {
      [only] => only,
      _ => 0,
   };
   let mut owners = OWNERS.lock().unwrap_or_else(PoisonError::into_inner);
   owners.retain(|&(seen, ..)| seen != arc);
   if owners.len() >= MOST_OWNERS {
      owners.remove(0);
   }
   owners.push((arc, user, now));
   (user != 0).then_some(user)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn one_account_behind_every_read_wins() {
      assert_eq!(single(&[(0x40, 7)]), Some((0x40, 7)));
      assert_eq!(single(&[(0x40, 7), (0x40, 7)]), Some((0x40, 7)));
      assert_eq!(single(&[]), None);
      assert_eq!(single(&[(0x40, 7), (0x80, 8)]), None);
   }
}
