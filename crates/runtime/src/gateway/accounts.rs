use std::{
   collections::BTreeMap,
   ffi::c_void,
   sync::Mutex,
   time::{
      Duration,
      Instant,
   },
};

use crate::shared::held;

const KNOWN_FOR: Duration = Duration::from_mins(1);
const UNKNOWN_FOR: Duration = Duration::from_secs(5);
const MOST: usize = 16;
const OWN_DEVICES: &str = "SESSIONS_REPLACE";

struct Owner {
   account: Option<u64>,
   since:   Instant,
}

static OWNERS: Mutex<BTreeMap<usize, Owner>> = Mutex::new(BTreeMap::new());

const fn counts_for(account: Option<u64>) -> Duration {
   match account {
      Some(_) => KNOWN_FOR,
      None => UNKNOWN_FOR,
   }
}

fn ask(store: *mut c_void) -> Option<u64> {
   let has_login = crate::store::accounts(&crate::state()?.folder_for_files());
   crate::platform()?.store_owner(store, &has_login)
}

pub(super) fn of(store: *mut c_void) -> Option<u64> {
   let place = store.addr();
   if let Some(owner) = held(&OWNERS).get(&place)
      && owner.since.elapsed() < counts_for(owner.account)
   {
      return owner.account;
   }
   let account = ask(store);
   let mut owners = held(&OWNERS);
   if owners.len() >= MOST && !owners.contains_key(&place) {
      owners.clear();
   }
   let since = Instant::now();
   owners.insert(place, Owner { account, since });
   account
}

pub(super) fn meant_for(wanted: Option<u64>, account: Option<u64>) -> bool {
   let both = wanted.zip(account);
   both.is_none_or(|(wanted, account)| wanted == account)
}

fn wanted(event: &str, seen: Option<u64>, me: impl FnOnce() -> Option<u64>) -> Option<u64> {
   seen.or_else(|| (event == OWN_DEVICES).then(me).flatten())
}

pub(super) fn on_screen(store: *mut c_void, event: &str) -> bool {
   let seen = crate::platform().and_then(|platform| platform.session_account());
   let front = wanted(event, seen, crate::account::person_signed_in);
   front.is_none() || meant_for(front, of(store))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_a_different_account_is_left_out() {
      for (wanted, account, meant) in [
         (Some(11), Some(11), true),
         (Some(11), Some(22), false),
         (Some(11), None, true),
         (None, Some(22), true),
         (None, None, true),
      ] {
         assert_eq!(meant_for(wanted, account), meant, "{wanted:?} {account:?}");
      }
   }

   #[test]
   fn own_devices_go_to_the_account_plugins_know_until_one_is_seen() {
      let me = || Some(11);
      assert_eq!(wanted(OWN_DEVICES, None, me), Some(11));
      assert_eq!(wanted(OWN_DEVICES, Some(22), me), Some(22));
      assert_eq!(wanted(OWN_DEVICES, None, || None), None);
      assert_eq!(wanted("READY_SUPPLEMENTAL", None, me), None);
      assert_eq!(wanted("READY_SUPPLEMENTAL", Some(22), me), Some(22));
   }

   #[test]
   fn an_unknown_owner_is_asked_for_again_soon() {
      assert!(counts_for(None) < counts_for(Some(11)));
      let store = std::ptr::without_provenance_mut(0x10);
      assert_eq!(of(store), None);
      let remembered = |change: &dyn Fn(&mut Owner)| change(held(&OWNERS).get_mut(&0x10).unwrap());
      remembered(&|owner| owner.account = Some(11));
      assert_eq!(of(store), Some(11));
      remembered(&|owner| owner.since = Instant::now().checked_sub(KNOWN_FOR).unwrap());
      assert_eq!(of(store), None);
   }
}
