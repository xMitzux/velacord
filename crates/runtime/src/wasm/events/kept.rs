use std::sync::Mutex;

use phoenix_sigs::registry::EventNumber;
use serde_json::Value as Json;

use super::{
   fits,
   latest,
};
use crate::{
   theme_in_use,
   wasm::{
      bindings::velacord::api::events::Only,
      data::snowflake,
      lock,
      next_id,
      packed::Packed,
      session::detach,
   },
};

pub const KEPT_EVENT: &str = "READY_SUPPLEMENTAL";

const SESSIONS: &str = "SESSIONS_REPLACE";
const LISTS: usize = 48;
const LIST_BYTES: usize = 24 << 20;

static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
static SIGNED_IN_LAST: Mutex<Option<u64>> = Mutex::new(None);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
   Login,
   Friends,
   Sessions,
   Presence,
   Voice,
   MemberList,
   Settings,
}

impl Kind {
   pub(super) fn of(name: &str) -> Option<Self> {
      Some(match name {
         theme_in_use::LOGIN => Self::Login,
         KEPT_EVENT => Self::Friends,
         SESSIONS => Self::Sessions,
         "PRESENCE_UPDATE" => Self::Presence,
         "VOICE_STATE_UPDATE" => Self::Voice,
         "GUILD_MEMBER_LIST_UPDATE" => Self::MemberList,
         theme_in_use::CHANGE => Self::Settings,
         _ => return None,
      })
   }

   fn worth_keeping(self, json: &str) -> bool {
      match self {
         Self::MemberList => json.contains(r#""SYNC""#),
         Self::Presence => !json.contains(r#""guild_id":""#),
         Self::Login | Self::Friends | Self::Sessions | Self::Voice | Self::Settings => true,
      }
   }
}

#[must_use]
pub fn may_keep(name: &str) -> bool {
   Kind::of(name).is_some()
}

#[must_use]
pub fn keeps(name: &str, json: &str) -> bool {
   Kind::of(name).is_some_and(|kind| kind.worth_keeping(json))
}

struct Kept {
   id:      u64,
   event:   EventNumber,
   account: Option<u64>,
   list:    Option<List>,
   text:    Packed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct List {
   key:   String,
   guild: Option<u64>,
   bytes: usize,
}

impl List {
   fn in_update(json: &str) -> Option<Self> {
      #[derive(serde::Deserialize)]
      struct Change {
         #[serde(default)]
         op:    Json,
         #[serde(default)]
         range: Json,
      }

      #[derive(serde::Deserialize)]
      struct Update {
         #[serde(default)]
         guild_id: Json,
         #[serde(default)]
         id:       Json,
         ops:      Vec<Change>,
      }

      let update: Update = serde_json::from_str(json).ok()?;
      let synced = update.ops.iter().filter(|change| change.op == "SYNC");
      let ranges = synced
         .map(|change| change.range.to_string())
         .collect::<Vec<_>>();
      (!ranges.is_empty()).then(|| {
         Self {
            key:   [
               update.guild_id.to_string(),
               update.id.to_string(),
               ranges.concat(),
            ]
            .join(" "),
            guild: snowflake(&update.guild_id),
            bytes: json.len(),
         }
      })
   }
}

impl Kept {
   fn replaces(&self, old: &Self) -> bool {
      match (&self.list, &old.list) {
         (Some(new), Some(old)) => new.key == old.key,
         (None, _) => self.event == old.event && !self.of_another_account(old),
         (Some(_), None) => false,
      }
   }

   fn of_another_account(&self, other: &Self) -> bool {
      let both = self.account.zip(other.account);
      both.is_some_and(|(one, other)| one != other)
   }

   fn suits(&self, event: EventNumber, only: &Only) -> bool {
      let elsewhere = |list: &List| only.guild.is_some_and(|guild| list.guild != Some(guild));
      self.event == event && !self.list.as_ref().is_some_and(elsewhere)
   }
}

fn drop_old_lists(kept: &mut Vec<Kept>) {
   let (mut lists, mut bytes) = (0, 0);
   let newest_first = kept.iter().rev().map(|kept| {
      kept.list.as_ref().is_none_or(|list| {
         lists += 1;
         bytes += list.bytes;
         lists <= LISTS && bytes <= LIST_BYTES
      })
   });
   let mut stays = newest_first.collect::<Vec<_>>();
   kept.retain(|_| stays.pop().unwrap_or_default());
}

fn put(event: EventNumber, account: Option<u64>, list: Option<List>, json: &str) {
   let fresh = Kept {
      id: next_id(),
      event,
      account,
      list,
      text: Packed::plain(json),
   };
   let to_pack = fresh
      .text
      .worth_packing()
      .then(|| (fresh.id, fresh.text.clone()));
   let mut kept = lock(&KEPT);
   kept.retain(|old| !fresh.replaces(old));
   kept.push(fresh);
   drop_old_lists(&mut kept);
   drop(kept);
   if let Some((id, text)) = to_pack {
      detach(move || {
         if let Some(small) = text.pack()
            && let Some(kept) = lock(&KEPT).iter_mut().find(|kept| kept.id == id)
         {
            kept.text = small;
         }
      });
   }
}

struct SignIn {
   account:  Option<u64>,
   sessions: Json,
   settings: Option<String>,
}

impl SignIn {
   fn read(login: &str) -> Option<Self> {
      #[derive(serde::Deserialize)]
      struct User {
         id: Json,
      }

      #[derive(serde::Deserialize)]
      struct Login {
         #[serde(default)]
         sessions: Json,
         user:     Option<User>,
         #[serde(default, rename = "user_settings_proto")]
         settings: Option<String>,
      }

      let login: Login = serde_json::from_str(login).ok()?;
      Some(Self {
         account:  login.user.and_then(|user| snowflake(&user.id)),
         sessions: login.sessions,
         settings: login.settings,
      })
   }

   fn own_sessions(self, me: impl FnOnce() -> Option<u64>) -> Option<Json> {
      let somebody_else = self
         .account
         .zip(me())
         .is_some_and(|(account, me)| account != me);
      Some(self.sessions).filter(|sessions| sessions.is_array() && !somebody_else)
   }
}

fn bring_others_up_to_date(event: EventNumber, account: Option<u64>) {
   let others = lock(&KEPT)
      .iter()
      .filter(|kept| kept.event == event && kept.account != account)
      .map(|kept| (kept.id, kept.text.clone()))
      .collect::<Vec<_>>();
   for (id, text) in others {
      let Some(mut friends) = text.parse() else {
         continue;
      };
      latest::update(&mut friends);
      let text = Packed::plain(&friends.to_string());
      let text = text.pack().unwrap_or(text);
      if let Some(kept) = lock(&KEPT).iter_mut().find(|kept| kept.id == id) {
         kept.text = text;
      }
   }
}

pub(super) fn store(
   kind: Kind,
   event: EventNumber,
   json: &str,
   parsed: impl FnOnce() -> Option<Json>,
) -> bool {
   if !kind.worth_keeping(json) {
      return false;
   }
   match kind {
      Kind::Login => {
         let login = SignIn::read(json);
         *lock(&SIGNED_IN_LAST) = login.as_ref().and_then(|login| login.account);
         if let Some(login) = &login
            && let Some(settings) = &login.settings
         {
            theme_in_use::at_login(login.account, settings);
         }
         if let Some(event) = crate::gateway::event(SESSIONS)
            && let Some(sessions) =
               login.and_then(|login| login.own_sessions(crate::account::person_signed_in))
         {
            put(event, None, None, &sessions.to_string());
         }
         false
      },
      Kind::Sessions => {
         put(event, None, None, json);
         false
      },
      Kind::Presence => {
         parsed().into_iter().for_each(latest::presence);
         false
      },
      Kind::Voice => {
         parsed().iter().for_each(latest::voice);
         false
      },
      Kind::Settings => {
         theme_in_use::changed(crate::account::person_signed_in(), json);
         false
      },
      Kind::Friends => {
         let account = *lock(&SIGNED_IN_LAST);
         bring_others_up_to_date(event, account);
         latest::start_over();
         put(event, account, None, json);
         true
      },
      Kind::MemberList => {
         let list = List::in_update(json);
         let found = list.is_some();
         if found {
            put(event, None, list, json);
         }
         found
      },
   }
}

pub fn of_another_account(name: &str, account: Option<u64>, json: &str) {
   match name {
      theme_in_use::CHANGE if account.is_some() => theme_in_use::changed(account, json),
      theme_in_use::LOGIN => {
         if let Some(login) = SignIn::read(json)
            && let Some(settings) = login.settings
         {
            theme_in_use::at_login(login.account.or(account), &settings);
         }
      },
      _ => {},
   }
}

#[must_use]
pub fn own_sessions() -> Option<Json> {
   let event = crate::gateway::event(SESSIONS)?;
   let text = lock(&KEPT)
      .iter()
      .find(|kept| kept.event == event)?
      .text
      .clone();
   text.parse()
}

fn read(event: EventNumber, only: &Only, known: &[u64]) -> Vec<(u64, Json)> {
   let kept = lock(&KEPT);
   let wanted = kept
      .iter()
      .filter(|kept| kept.suits(event, only) && !known.contains(&kept.id));
   let texts = wanted
      .map(|kept| (kept.id, kept.text.clone()))
      .collect::<Vec<_>>();
   drop(kept);
   let parsed = texts
      .into_iter()
      .filter_map(|(id, text)| Some((id, text.parse()?)));
   parsed.filter(|(_, json)| fits(only, json)).collect()
}

pub(super) fn catch_up(
   event: EventNumber,
   name: &str,
   only: &Only,
   listen: impl FnOnce(),
) -> Vec<Json> {
   let mut found = read(event, only, &[]);
   listen();
   let known = found.iter().map(|(id, _)| *id).collect::<Vec<_>>();
   let newer = read(event, only, &known);
   let current = lock(&KEPT).iter().map(|kept| kept.id).collect::<Vec<_>>();
   found.retain(|(id, _)| current.contains(id));
   let mut events = found
      .into_iter()
      .chain(newer)
      .map(|(_, json)| json)
      .collect::<Vec<_>>();
   if name == KEPT_EVENT {
      events.iter_mut().for_each(latest::update);
   }
   events
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::registry::{
      EventRow,
      EventTable,
   };
   use serde_json::json;

   use super::*;

   fn event() -> EventNumber {
      let only = EventRow {
         name:    LIST.to_owned(),
         handler: 0,
         slots:   Vec::new(),
      };
      EventTable::from_entries(vec![only]).id(LIST).unwrap()
   }

   const LIST: &str = "GUILD_MEMBER_LIST_UPDATE";

   fn sync(guild: &str, from: u32) -> String {
      let range = [from, from + 99];
      json!({ "guild_id": guild, "id": "everyone", "ops": [{ "op": "SYNC", "range": range }] })
         .to_string()
   }

   fn kept(id: u64, list: Option<(&str, usize)>) -> Kept {
      Kept {
         id,
         event: event(),
         account: None,
         list: list.map(|(key, bytes)| {
            List {
               key: key.to_owned(),
               guild: Some(1),
               bytes,
            }
         }),
         text: Packed::plain("{}"),
      }
   }

   fn ids(kept: &[Kept]) -> Vec<u64> {
      kept.iter().map(|kept| kept.id).collect()
   }

   #[test]
   fn only_whole_member_lists_and_friends_are_worth_keeping() {
      let change = json!({ "guild_id": "1", "ops": [{ "op": "UPDATE" }] }).to_string();
      assert!(keeps(LIST, &sync("1", 0)) && !keeps(LIST, &change));
      assert!(List::in_update(&change).is_none());
      assert!(keeps("PRESENCE_UPDATE", r#"{"user":{"id":"1"}}"#));
      assert!(!keeps("PRESENCE_UPDATE", r#"{"guild_id":"1"}"#));
      assert!(keeps(KEPT_EVENT, "{}") && keeps("READY", "{}"));
      assert!(!may_keep("MESSAGE_CREATE"));
   }

   #[test]
   fn a_list_is_known_by_server_name_and_range() {
      let list = |json: &str| List::in_update(json).unwrap();
      assert_eq!(list(&sync("1", 0)), list(&sync("1", 0)));
      assert_ne!(list(&sync("1", 0)).key, list(&sync("1", 100)).key);
      assert_ne!(list(&sync("1", 0)).key, list(&sync("2", 0)).key);
      assert_eq!(list(&sync("2", 0)).guild, Some(2));
   }

   #[test]
   fn the_oldest_lists_go_first_when_there_are_too_many() {
      let mut many = vec![kept(0, None)];
      many.extend((1..=50).map(|id| kept(id, Some(("list", 1)))));
      drop_old_lists(&mut many);
      assert_eq!(many.len(), LISTS + 1);
      assert_eq!(ids(&many)[..2], [0, 3]);
      let mut big = vec![
         kept(1, Some(("a", 10))),
         kept(2, Some(("b", LIST_BYTES - 5))),
         kept(3, None),
         kept(4, Some(("c", 5))),
      ];
      drop_old_lists(&mut big);
      assert_eq!(ids(&big), [2, 3, 4]);
   }

   #[test]
   fn a_new_entry_only_replaces_its_own_kind() {
      let plain = kept(1, None);
      let list = kept(2, Some(("a", 1)));
      assert!(kept(3, None).replaces(&plain));
      assert!(!kept(3, Some(("a", 1))).replaces(&plain));
      assert!(kept(3, Some(("a", 9))).replaces(&list));
      assert!(!kept(3, Some(("b", 1))).replaces(&list));
   }

   #[test]
   fn every_account_keeps_its_own_friends() {
      let of = |id, account| {
         Kept {
            account,
            ..kept(id, None)
         }
      };
      let first = of(1, Some(11));
      assert!(!of(2, Some(22)).replaces(&first));
      assert!(of(2, Some(11)).replaces(&first));
      assert!(of(2, None).replaces(&first) && first.replaces(&of(2, None)));
   }

   #[test]
   fn a_list_of_another_server_does_not_suit() {
      let only = |guild| {
         Only {
            channel: None,
            guild,
            author: None,
         }
      };
      let list = kept(1, Some(("a", 1)));
      let suits = |kept: &Kept, guild| kept.suits(event(), &only(guild));
      assert!(suits(&list, None) && suits(&list, Some(1)) && !suits(&list, Some(2)));
      assert!(suits(&kept(1, None), Some(2)));
   }

   #[test]
   fn the_login_tells_the_own_sessions() {
      let login = r#"{"v":9,"sessions":[{"status":"dnd"}],"guilds":[]}"#;
      let own = |login| SignIn::read(login).unwrap().own_sessions(|| Some(11));
      assert_eq!(own(login).unwrap()[0]["status"], "dnd");
      assert!(own(r#"{"v":9}"#).is_none() && own(r#"{"sessions":1}"#).is_none());
   }

   #[test]
   fn the_login_of_another_account_tells_nothing_about_the_own_sessions() {
      let login = r#"{"user":{"id":"22"},"sessions":[{"status":"online"}]}"#;
      let known_to = |me| SignIn::read(login).unwrap().own_sessions(|| me).is_some();
      assert_eq!(SignIn::read(login).unwrap().account, Some(22));
      assert!(!known_to(Some(11)) && known_to(Some(22)) && known_to(None));
   }
}
