mod fold;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use fold::{
   fold,
   usable,
};
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   storage,
   stores::{
      Cell,
      Rows,
      sql,
   },
   ui::notify,
};
use velacord_sdk::Event;

const FRIEND: u64 = 1;
const BLOCKED: u64 = 2;
const INCOMING_REQUEST: u64 = 3;
const NOTIFIED_KEY: &str = "notified";
const NOTIFIED_LIMIT: usize = 500;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "messages",
      title = "New direct messages",
      description = "Check people who message you and are not blocked",
      default = true
   )]
   messages: bool,
   #[setting(
      key = "requests",
      title = "Friend requests",
      description = "Check people who send you a friend request",
      default = true
   )]
   requests: bool,
   #[setting(
      key = "pictures",
      title = "Same profile picture",
      description = "Also warn when someone uses the exact same profile picture as a person you blocked",
      default = true
   )]
   pictures: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Load,
   Messages,
   RelationshipAdd,
   RelationshipUpdate,
   RelationshipRemove,
}

#[derive(Clone)]
struct Person {
   label:  String,
   names:  Vec<String>,
   avatar: Option<String>,
}

#[derive(Default)]
struct State {
   me:       Option<u64>,
   loaded:   bool,
   friends:  HashSet<u64>,
   blocked:  HashMap<u64, Person>,
   notified: Vec<u64>,
   hooks:    Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

#[derive(Clone, Copy)]
enum Contact {
   Message,
   Request,
}

fn snowflake(value: &Value) -> Option<u64> {
   match value.kind() {
      Kind::Text => value.text()?.trim().parse().ok(),
      _ => value.unsigned(),
   }
   .filter(|id| *id != 0)
}

fn cell_text(rows: &Rows, row: usize, column: usize) -> Option<String> {
   match rows.rows.get(row)?.get(column)? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Real(_) | Cell::Null => None,
   }
}

fn key_id(key: &str) -> Option<u64> {
   key.rsplit(':').next()?.trim().parse().ok().filter(|id| *id != 0)
}

fn label(username: Option<&str>, display: Option<&str>, id: u64) -> String {
   match (display.filter(|name| !name.is_empty()), username.filter(|name| !name.is_empty())) {
      (Some(display), Some(username)) if display != username => format!("{display} (@{username})"),
      (_, Some(username)) => format!("@{username}"),
      (Some(display), None) => display.to_owned(),
      (None, None) => format!("user {id}"),
   }
}

fn person(username: Option<String>, display: Option<String>, avatar: Option<String>, id: u64) -> Person {
   let names = [&username, &display]
      .into_iter()
      .flatten()
      .map(|name| fold(name))
      .filter(|folded| usable(folded))
      .collect();
   Person {
      label: label(username.as_deref(), display.as_deref(), id),
      names,
      avatar: avatar.filter(|hash| !hash.is_empty()),
   }
}

fn person_from_json(user: &Value, id: u64) -> Person {
   let text = |key: &str| user.get(key).and_then(|value| value.text());
   person(text("username"), text("global_name"), text("avatar"), id)
}

fn load_notified() -> Vec<u64> {
   storage::get(NOTIFIED_KEY)
      .and_then(|json| Value::parse(&json))
      .map(|list| list.items().iter().filter_map(snowflake).collect())
      .unwrap_or_default()
}

fn save_notified(list: &[u64]) {
   let json = format!(
      "[{}]",
      list.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",")
   );
   if let Err(err) = storage::set(NOTIFIED_KEY, &json) {
      write(Level::Warn, &format!("saving notified list: {}", err.name()));
   }
}

async fn load() {
   let rows = match sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.user_id'), json_extract(CAST(v AS TEXT), '$.type') \
       FROM relationships"
         .to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("could not read relationships: {err}"));
         return;
      },
   };
   let mut friends = HashSet::new();
   let mut blocked_ids = Vec::new();
   for row in 0..rows.rows.len() {
      let Some(id) = cell_text(&rows, row, 1)
         .and_then(|id| id.parse().ok())
         .or_else(|| cell_text(&rows, row, 0).and_then(|key| key_id(&key)))
      else {
         continue;
      };
      match cell_text(&rows, row, 2).and_then(|kind| kind.parse::<u64>().ok()) {
         Some(FRIEND) => {
            friends.insert(id);
         },
         Some(BLOCKED) => blocked_ids.push(id),
         _ => {},
      }
   }
   let mut blocked = HashMap::new();
   for chunk in blocked_ids.chunks(200) {
      let marks = vec!["?"; chunk.len()].join(",");
      let users = sql(
         format!(
            "SELECT k, json_extract(CAST(v AS TEXT), '$.username'), \
             json_extract(CAST(v AS TEXT), '$.global_name'), \
             json_extract(CAST(v AS TEXT), '$.avatar') FROM users WHERE k IN ({marks})"
         ),
         chunk.iter().map(|id| format!("{id:020}")).collect(),
      )
      .await;
      let Ok(users) = users else {
         continue;
      };
      for row in 0..users.rows.len() {
         let Some(id) = cell_text(&users, row, 0).and_then(|key| key_id(&key)) else {
            continue;
         };
         let found = person(
            cell_text(&users, row, 1),
            cell_text(&users, row, 2),
            cell_text(&users, row, 3),
            id,
         );
         blocked.insert(id, found);
      }
   }
   for id in blocked_ids {
      blocked.entry(id).or_insert_with(|| person(None, None, None, id));
   }
   STATE.with_borrow_mut(|state| {
      state.friends = friends;
      state.blocked = blocked;
      state.loaded = true;
   });
}

fn matching(candidate: &Person, pictures: bool) -> Option<(String, bool)> {
   STATE.with_borrow(|state| {
      for blocked in state.blocked.values() {
         if candidate.names.iter().any(|name| blocked.names.contains(name)) {
            return Some((blocked.label.clone(), false));
         }
      }
      if pictures && let Some(avatar) = &candidate.avatar {
         for blocked in state.blocked.values() {
            if blocked.avatar.as_ref() == Some(avatar) {
               return Some((blocked.label.clone(), true));
            }
         }
      }
      None
   })
}

fn check(id: u64, candidate: &Person, contact: Contact) {
   let options = Options::load();
   let wanted = match contact {
      Contact::Message => options.messages,
      Contact::Request => options.requests,
   };
   if !wanted {
      return;
   }
   let skip = STATE.with_borrow(|state| {
      !state.loaded
         || state.me == Some(id)
         || state.friends.contains(&id)
         || state.blocked.contains_key(&id)
         || state.notified.contains(&id)
   });
   if skip {
      return;
   }
   let Some((blocked, picture)) = matching(candidate, options.pictures) else {
      return;
   };
   let list = STATE.with_borrow_mut(|state| {
      state.notified.push(id);
      if state.notified.len() > NOTIFIED_LIMIT {
         let extra = state.notified.len() - NOTIFIED_LIMIT;
         state.notified.drain(..extra);
      }
      state.notified.clone()
   });
   save_notified(&list);
   let did = match contact {
      Contact::Message => "messaged you",
      Contact::Request => "sent you a friend request",
   };
   let reason = if picture {
      format!("They use the same profile picture as {blocked}, who you blocked.")
   } else {
      format!("Their name matches {blocked}, who you blocked.")
   };
   notify(
      "Someone you blocked may be back",
      Some(&format!(
         "{} {did}. {reason} It may be a new account made to get around your block.",
         candidate.label
      )),
      false,
   );
}

fn relationship_user(json: &Value) -> Option<u64> {
   json
      .get("id")
      .as_ref()
      .and_then(snowflake)
      .or_else(|| json.get("user_id").as_ref().and_then(snowflake))
      .or_else(|| json.get("user").and_then(|user| snowflake(&user.get("id")?)))
}

struct BlockEvasionAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [gateway],
   description: "Warns you when someone who messages you or sends a friend request looks like a person you blocked",
   version: "1.0.1",
   author: "Velacord",
   warning: "Keeps the IDs of people it already warned you about on this PC",
)]
impl Plugin for BlockEvasionAlert {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Messages, Event::MessageCreate),
         (Hook::RelationshipAdd, Event::RelationshipAdd),
         (Hook::RelationshipUpdate, Event::RelationshipUpdate),
         (Hook::RelationshipRemove, Event::RelationshipRemove),
      ] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{} is not tracked: {}", event.name(), err.name())),
         }
      }
      let notified = load_notified();
      STATE.with_borrow_mut(|state| {
         state.me = current_user();
         state.hooks = hooks;
         state.notified = notified;
      });
      defer(Hook::Load.into(), 0);
      Ok(())
   }

   async fn deferred(tag: Hook, _id: u64) {
      if tag == Hook::Load {
         load().await;
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Messages => {
            if payload.guild().is_some() || json.get("guild_id").as_ref().and_then(snowflake).is_some() {
               return;
            }
            let Some(author) = json.get("author") else {
               return;
            };
            let Some(id) = author.get("id").as_ref().and_then(snowflake) else {
               return;
            };
            if author.get("bot").and_then(|bot| bot.boolean()) == Some(true) {
               return;
            }
            check(id, &person_from_json(&author, id), Contact::Message);
         },
         Hook::RelationshipAdd | Hook::RelationshipUpdate => {
            let Some(id) = relationship_user(&json) else {
               return;
            };
            let kind = json.get("type").and_then(|kind| kind.unsigned());
            let user = json.get("user");
            match kind {
               Some(BLOCKED) => {
                  let known = STATE.with_borrow(|state| state.blocked.get(&id).cloned());
                  let found = user
                     .as_ref()
                     .map(|user| person_from_json(user, id))
                     .or(known)
                     .unwrap_or_else(|| person(None, None, None, id));
                  STATE.with_borrow_mut(|state| {
                     state.friends.remove(&id);
                     state.blocked.insert(id, found);
                  });
               },
               Some(FRIEND) => {
                  STATE.with_borrow_mut(|state| {
                     state.blocked.remove(&id);
                     state.friends.insert(id);
                  });
               },
               Some(INCOMING_REQUEST) => {
                  STATE.with_borrow_mut(|state| {
                     state.blocked.remove(&id);
                  });
                  if tag == Hook::RelationshipAdd && let Some(user) = user {
                     check(id, &person_from_json(&user, id), Contact::Request);
                  }
               },
               Some(_) => {
                  STATE.with_borrow_mut(|state| {
                     state.blocked.remove(&id);
                  });
               },
               None => {},
            }
         },
         Hook::RelationshipRemove => {
            let Some(id) = relationship_user(&json) else {
               return;
            };
            STATE.with_borrow_mut(|state| {
               state.blocked.remove(&id);
               state.friends.remove(&id);
            });
         },
         Hook::Load => {},
      }
   }
}
