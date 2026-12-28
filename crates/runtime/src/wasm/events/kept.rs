use std::sync::Mutex;

use phoenix_sigs::registry::EventId;
use serde_json::Value as Json;

use super::{
   fits,
   latest,
};
use crate::wasm::{
   bindings::velacord::plugin::gateway::Filter,
   entities::snowflake,
   lock,
   next_id,
   packed::Packed,
   session::detach,
};

pub const KEPT_EVENT: &str = "READY_SUPPLEMENTAL";

const SESSIONS: &str = "SESSIONS_REPLACE";
const LISTS: usize = 48;
const LIST_BYTES: usize = 24 << 20;

static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
   Login,
   Friends,
   Sessions,
   Presence,
   Voice,
   MemberList,
}

impl Kind {
   pub(super) fn of(name: &str) -> Option<Self> {
      Some(match name {
         "READY" => Self::Login,
         KEPT_EVENT => Self::Friends,
         SESSIONS => Self::Sessions,
         "PRESENCE_UPDATE" => Self::Presence,
         "VOICE_STATE_UPDATE" => Self::Voice,
         "GUILD_MEMBER_LIST_UPDATE" => Self::MemberList,
         _ => return None,
      })
   }

   fn worth_keeping(self, json: &str) -> bool {
      match self {
         Self::MemberList => json.contains(r#""SYNC""#),
         Self::Presence => !json.contains(r#""guild_id":""#),
         Self::Login | Self::Friends | Self::Sessions | Self::Voice => true,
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
   id:    u64,
   event: EventId,
   list:  Option<List>,
   text:  Packed,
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
         (None, _) => self.event == old.event,
         (Some(_), None) => false,
      }
   }

   fn suits(&self, event: EventId, filter: &Filter) -> bool {
      let elsewhere = |list: &List| filter.guild.is_some_and(|guild| list.guild != Some(guild));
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

fn put(event: EventId, list: Option<List>, json: &str) {
   let fresh = Kept {
      id: next_id(),
      event,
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

fn sessions_in(login: &str, me: impl FnOnce() -> Option<u64>) -> Option<Json> {
   #[derive(serde::Deserialize)]
   struct User {
      id: Json,
   }

   #[derive(serde::Deserialize)]
   struct Login {
      sessions: Json,
      user:     Option<User>,
   }

   let login: Login = serde_json::from_str(login).ok()?;
   let signed_in = login.user.and_then(|user| snowflake(&user.id));
   let somebody_else = signed_in
      .zip(me())
      .is_some_and(|(signed_in, me)| signed_in != me);
   Some(login.sessions).filter(|sessions| sessions.is_array() && !somebody_else)
}

pub(super) fn store(
   kind: Kind,
   event: EventId,
   json: &str,
   parsed: impl FnOnce() -> Option<Json>,
) -> bool {
   if !kind.worth_keeping(json) {
      return false;
   }
   match kind {
      Kind::Login => {
         if let Some(event) = crate::gateway::event(SESSIONS)
            && let Some(sessions) = sessions_in(json, crate::account::current_user)
         {
            put(event, None, &sessions.to_string());
         }
         false
      },
      Kind::Sessions => {
         put(event, None, json);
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
      Kind::Friends => {
         latest::start_over();
         put(event, None, json);
         true
      },
      Kind::MemberList => {
         let list = List::in_update(json);
         let found = list.is_some();
         if found {
            put(event, list, json);
         }
         found
      },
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

fn read(event: EventId, filter: &Filter, known: &[u64]) -> Vec<(u64, Json)> {
   let kept = lock(&KEPT);
   let wanted = kept
      .iter()
      .filter(|kept| kept.suits(event, filter) && !known.contains(&kept.id));
   let texts = wanted
      .map(|kept| (kept.id, kept.text.clone()))
      .collect::<Vec<_>>();
   drop(kept);
   let parsed = texts
      .into_iter()
      .filter_map(|(id, text)| Some((id, text.parse()?)));
   parsed.filter(|(_, json)| fits(filter, json)).collect()
}

pub(super) fn catch_up(
   event: EventId,
   name: &str,
   filter: &Filter,
   listen: impl FnOnce(),
) -> Vec<Json> {
   let mut found = read(event, filter, &[]);
   listen();
   let known = found.iter().map(|(id, _)| *id).collect::<Vec<_>>();
   let newer = read(event, filter, &known);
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
      GatewayEntry,
      GatewayRegistry,
   };
   use serde_json::json;

   use super::*;

   fn event() -> EventId {
      let only = GatewayEntry {
         name:    LIST.to_owned(),
         handler: 0,
         slots:   Vec::new(),
      };
      GatewayRegistry::from_entries(vec![only]).id(LIST).unwrap()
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
   fn a_list_of_another_server_does_not_suit() {
      let filter = |guild| {
         Filter {
            channel: None,
            guild,
            author: None,
         }
      };
      let list = kept(1, Some(("a", 1)));
      let suits = |kept: &Kept, guild| kept.suits(event(), &filter(guild));
      assert!(suits(&list, None) && suits(&list, Some(1)) && !suits(&list, Some(2)));
      assert!(suits(&kept(1, None), Some(2)));
   }

   #[test]
   fn the_login_tells_the_own_sessions() {
      let login = r#"{"v":9,"sessions":[{"status":"dnd"}],"guilds":[]}"#;
      let me = || Some(11);
      assert_eq!(sessions_in(login, me).unwrap()[0]["status"], "dnd");
      assert!(sessions_in(r#"{"v":9}"#, me).is_none());
      assert!(sessions_in(r#"{"sessions":1}"#, me).is_none());
   }

   #[test]
   fn the_login_of_another_account_tells_nothing_about_the_own_sessions() {
      let login = r#"{"user":{"id":"22"},"sessions":[{"status":"online"}]}"#;
      assert!(sessions_in(login, || Some(11)).is_none());
      assert!(sessions_in(login, || Some(22)).is_some());
      assert!(sessions_in(login, || None).is_some());
   }
}
