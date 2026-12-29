use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   events::{
      self,
      Event,
   },
   past::{
      self,
      Cell,
   },
   rest,
};

use super::{
   Hook,
   library,
   profile,
   show,
};

pub const NITRO: u64 = 2;
const NO_NITRO: u64 = 0;
const MYSELF: &str = "/users/@me";
const SAVED_MYSELF: &str = "SELECT CAST(v AS TEXT) FROM meta WHERE k = 'me' LIMIT 1";
const PERK_BITS: [u32; 2] = [17, 27];
const BIGGEST_NUMBER: u64 = (1 << 53) - 1;

#[derive(Default)]
struct Account {
   user:      Option<u64>,
   tier:      Option<u64>,
   plain:     Option<(u64, String)>,
   asking:    bool,
   ask_again: bool,
}

impl Account {
   fn is_new(&self, user: u64) -> bool {
      self.user.is_some_and(|known| known != user)
   }

   fn become_user(&mut self, user: u64) {
      if self.user == Some(user) {
         return;
      }
      if self.is_new(user) {
         self.tier = None;
         self.plain = self.plain.take().filter(|(owner, _)| *owner == user);
      }
      self.user = Some(user);
   }

   fn learn(&mut self, user: u64, told: Option<u64>) {
      self.become_user(user);
      self.tier = told.or(self.tier).or(Some(NO_NITRO));
   }

   fn start_asking(&mut self, always: bool) -> bool {
      if !always && self.tier.is_some() {
         return false;
      }
      if self.asking {
         self.ask_again |= always;
         return false;
      }
      self.asking = true;
      true
   }

   fn stop_asking(&mut self) -> bool {
      self.asking = std::mem::take(&mut self.ask_again);
      !self.asking
   }
}

thread_local! {
   static ACCOUNT: RefCell<Account> = RefCell::new(Account::default());
}

pub fn user() -> Option<u64> {
   ACCOUNT.with_borrow(|account| account.user).or_else(app::me)
}

pub fn has_nitro() -> bool {
   ACCOUNT.with_borrow(|account| account.tier != Some(NO_NITRO))
}

pub fn has_full_nitro() -> bool {
   ACCOUNT.with_borrow(|account| account.tier == Some(NITRO))
}

fn number_in(value: &Tree, key: &str) -> Option<u64> {
   value.field(key)?.as_id()
}

fn is_in_front(user: u64) -> bool {
   app::me().is_none_or(|front| front == user)
}

fn meet(user: u64) -> bool {
   let new = ACCOUNT.with_borrow(|account| account.is_new(user));
   if new {
      library::forget();
      show::forget();
   }
   new
}

pub fn seen(person: &Tree) {
   let Some(user) = number_in(person, "id").filter(|user| is_in_front(*user)) else {
      return;
   };
   meet(user);
   let told = number_in(person, "premium_type");
   ACCOUNT.with_borrow_mut(|account| account.learn(user, told));
}

fn keep_plain(person: &Tree, user: u64) {
   if person.at("perks").is_some() {
      let copy = person.json(false);
      ACCOUNT.with_borrow_mut(|account| account.plain = Some((user, copy)));
   }
}

pub fn before_change(person: &Tree) {
   let Some(user) = number_in(person, "id").filter(|user| is_in_front(*user)) else {
      return;
   };
   keep_plain(person, user);
}

async fn saved_person() -> Option<Tree> {
   let rows = past::ask(SAVED_MYSELF.to_owned(), Vec::new())
      .await
      .inspect_err(|err| app::warn(&format!("reading your account from Discord's cache: {err}")))
      .ok()?;
   let text = match rows.rows.first()?.first()? {
      Cell::Text(text) => text.clone(),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok()?,
      _ => return None,
   };
   Tree::parse(&text)
}

pub async fn read_tier() {
   let person = saved_person().await;
   let known = person.as_ref().and_then(|person| {
      let user = number_in(person, "id").filter(|user| is_in_front(*user))?;
      Some((person, user, number_in(person, "premium_type")))
   });
   let Some((person, user, told)) = known else {
      fetch_me(false).await;
      return;
   };
   meet(user);
   ACCOUNT.with_borrow_mut(|account| account.learn(user, told));
   if ACCOUNT.with_borrow(|account| account.plain.is_none()) {
      keep_plain(person, user);
   }
}

async fn ask() {
   let answer = match rest::get(MYSELF.to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => response.body.tree(),
      Ok(response) => {
         app::warn(&format!(
            "asking for your account: Discord answered {}",
            response.status
         ));
         return;
      },
      Err(err) => {
         app::warn(&format!("asking for your account: {}", err.name()));
         return;
      },
   };
   let Some(person) = answer else {
      app::warn("asking for your account: the answer can't be read");
      return;
   };
   let Some(user) = number_in(&person, "id").filter(|user| is_in_front(*user)) else {
      return;
   };
   meet(user);
   let tier = number_in(&person, "premium_type").unwrap_or(NO_NITRO);
   ACCOUNT.with_borrow_mut(|account| {
      account.become_user(user);
      account.tier = Some(tier);
   });
}

pub async fn fetch_me(always: bool) {
   if !ACCOUNT.with_borrow_mut(|account| account.start_asking(always)) {
      return;
   }
   loop {
      ask().await;
      if ACCOUNT.with_borrow_mut(Account::stop_asking) {
         return;
      }
   }
}

pub async fn switched(user: u64) {
   if !meet(user) {
      library::read_now();
   }
   ACCOUNT.with_borrow_mut(|account| account.become_user(user));
   fetch_me(true).await;
}

fn with_perks(bits: u64) -> u64 {
   PERK_BITS.iter().fold(bits, |bits, perk| {
      let more = bits | 1 << perk;
      if more > BIGGEST_NUMBER { bits } else { more }
   })
}

fn without_perks(bits: u64) -> u64 {
   PERK_BITS
      .iter()
      .fold(bits, |bits, perk| bits & !(1 << perk))
}

fn change_perks(person: &Tree, change: fn(u64) -> u64) {
   let Some(perks) = person.at("perks") else {
      return;
   };
   let Some(list) = perks
      .at("active_perks_bitmask")
      .filter(|list| list.sort() == Kind::List)
   else {
      return;
   };
   let items = list.items();
   let first = items.first().and_then(Tree::as_id).unwrap_or(0);
   let changed = change(first);
   if changed != first {
      let numbers = std::iter::once(changed.to_string())
         .chain(items.iter().skip(1).map(|it| it.json(false)))
         .collect::<Vec<_>>();
      if !perks.change("active_perks_bitmask", &format!("[{}]", numbers.join(","))) {
         app::warn("changing the perks of your account did not work");
      }
   }
}

pub fn unlock(person: &Tree) {
   change_perks(person, with_perks);
   let Some(settings) = person
      .at("perks")
      .and_then(|perks| perks.at("config_by_perk"))
   else {
      return;
   };
   for perk in PERK_BITS {
      settings.leave_out(&perk.to_string());
   }
}

fn lock_again(person: &Tree, real: Option<u64>) {
   if real == Some(NO_NITRO) {
      change_perks(person, without_perks);
   }
}

pub async fn sync_own(appearance: bool, extras: bool) {
   if ACCOUNT.with_borrow(|account| account.plain.is_none()) {
      if !appearance && !extras {
         return;
      }
      read_tier().await;
   }
   let known = ACCOUNT.with_borrow(|account| {
      let (_, copy) = account.plain.as_ref()?;
      Some((copy.clone(), account.tier))
   });
   let Some((copy, real)) = known else {
      return;
   };
   let Some(person) = Tree::parse(&copy) else {
      app::warn("syncing your account: the copy of it can't be read");
      return;
   };
   if appearance {
      unlock(&person);
   } else {
      lock_again(&person, real);
   }
   if extras {
      profile::dress_own_fully(&person).await;
   }
   if let Err(err) = events::feed(Event::UserUpdate, &person.json(false)) {
      app::warn(&format!("syncing your account: {}", err.name()));
   }
}

pub fn sync_soon() {
   app::later(Hook::Perks, 0);
}

#[cfg(test)]
mod tests {
   use super::*;

   const ME: u64 = 10;
   const OTHER: u64 = 20;

   #[test]
   fn a_missing_tier_keeps_what_is_known() {
      let mut account = Account::default();
      account.learn(ME, Some(2));
      account.learn(ME, None);
      assert_eq!(account.tier, Some(2));
      account.learn(OTHER, None);
      assert_eq!((account.user, account.tier), (Some(OTHER), Some(0)));
   }

   #[test]
   fn a_told_tier_replaces_the_known_one() {
      let mut account = Account::default();
      account.learn(ME, Some(2));
      account.learn(ME, Some(0));
      assert_eq!(account.tier, Some(0));
      account.learn(OTHER, Some(2));
      assert_eq!((account.user, account.tier), (Some(OTHER), Some(2)));
   }

   #[test]
   fn another_account_starts_empty() {
      let mut account = Account::default();
      account.learn(ME, Some(3));
      account.plain = Some((ME, "{}".to_owned()));
      account.become_user(ME);
      assert!(account.plain.is_some() && account.tier == Some(3));
      account.become_user(OTHER);
      assert!(account.plain.is_none() && account.tier.is_none());
   }

   #[test]
   fn a_second_question_is_possible_after_the_first() {
      let mut account = Account::default();
      account.learn(ME, Some(0));
      assert!(!account.start_asking(false));
      assert!(account.start_asking(true));
      assert!(!account.start_asking(false) && account.stop_asking());
      assert!(account.start_asking(true) && !account.start_asking(true));
      assert!(!account.stop_asking() && account.stop_asking());
      assert!(account.start_asking(true));
   }

   #[test]
   fn only_the_two_perks_change() {
      let both = 1 << 17 | 1 << 27;
      assert_eq!(with_perks(0), both);
      assert_eq!(with_perks(5 | 1 << 17), 5 | both);
      assert_eq!(without_perks(5 | both), 5);
      assert_eq!(with_perks(BIGGEST_NUMBER), BIGGEST_NUMBER);
      assert_eq!(with_perks(1 << 53), 1 << 53);
   }
}
