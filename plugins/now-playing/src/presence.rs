#![allow(dead_code)]

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
   },
};

use crate::{
   cache,
   velacord::plugin::{
      host::{
         current_user,
         now,
      },
      json::{
         Kind as JsonKind,
         Value,
      },
   },
};

pub const EVENTS: [&str; 7] = [
   "PRESENCE_UPDATE",
   "PRESENCES_REPLACE",
   "READY",
   "READY_SUPPLEMENTAL",
   "SESSIONS_REPLACE",
   "RELATIONSHIP_ADD",
   "RELATIONSHIP_REMOVE",
];

pub const PLAYING: i64 = 0;
pub const STREAMING: i64 = 1;
pub const LISTENING: i64 = 2;
pub const WATCHING: i64 = 3;
pub const CUSTOM: i64 = 4;
pub const COMPETING: i64 = 5;
const FRESH_MS: u64 = 3 * 60_000;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Act {
   pub kind:    i64,
   pub name:    String,
   pub details: Option<String>,
   pub state:   Option<String>,
   pub started: Option<u64>,
   pub url:     Option<String>,
}

impl Act {
   pub fn fresh(&self) -> bool {
      self.started.is_none_or(|started| now().saturating_sub(started) < FRESH_MS)
   }

   pub fn same(&self, other: &Self) -> bool {
      self.kind == other.kind && self.name == other.name
   }
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Presence {
   pub status: String,
   pub acts:   Vec<Act>,
   pub custom: Option<String>,
}

impl Presence {
   pub fn online(&self) -> bool {
      !self.status.is_empty() && self.status != "offline" && self.status != "invisible"
   }

   pub fn game(&self) -> Option<&Act> {
      self.acts.iter().find(|act| act.kind == PLAYING)
   }

   pub fn listening(&self) -> Option<&Act> {
      self.acts.iter().find(|act| act.kind == LISTENING)
   }

   pub fn has(&self, act: &Act) -> bool {
      self.acts.iter().any(|known| known.same(act))
   }
}

#[derive(Clone, Debug)]
pub struct Seen {
   pub user:    u64,
   pub before:  Option<Presence>,
   pub after:   Presence,
   pub seeding: bool,
}

impl Seen {
   pub fn started(&self) -> Vec<Act> {
      self.after
         .acts
         .iter()
         .filter(|act| !self.before.as_ref().is_some_and(|before| before.has(act)))
         .cloned()
         .collect()
   }

   pub fn stopped(&self) -> Vec<Act> {
      self.before
         .as_ref()
         .map(|before| {
            before
               .acts
               .iter()
               .filter(|act| !self.after.has(act))
               .cloned()
               .collect()
         })
         .unwrap_or_default()
   }

   pub fn known_before(&self) -> bool {
      self.before.is_some() || SEEDED.get()
   }
}

thread_local! {
   static PRESENCES: RefCell<HashMap<u64, Presence>> = RefCell::default();
   static FRIENDS: RefCell<HashSet<u64>> = RefCell::default();
   static FRIENDS_LOADED: Flag<bool> = const { Flag::new(false) };
   static SEEDED: Flag<bool> = const { Flag::new(false) };
   static MINE: RefCell<Option<Presence>> = const { RefCell::new(None) };
   static EXTRA: RefCell<HashSet<u64>> = RefCell::default();
}

const KEPT_LIMIT: usize = 5000;

pub fn also_follow(users: HashSet<u64>) {
   EXTRA.set(users);
}

fn followed(user: u64) -> bool {
   !FRIENDS_LOADED.get()
      || FRIENDS.with_borrow(|friends| friends.contains(&user))
      || EXTRA.with_borrow(|extra| extra.contains(&user))
}

fn stamp(activity: &Value, key: &str) -> Option<u64> {
   let stamps = activity.get("timestamps")?;
   let value = stamps.get(key)?;
   value.unsigned().or_else(|| value.number().map(|number| number as u64))
}

fn read_acts(list: Option<Value>) -> (Vec<Act>, Option<String>) {
   let mut acts = Vec::new();
   let mut custom = None;
   for activity in list.map(|list| list.items()).unwrap_or_default() {
      let kind = activity.get("type").and_then(|kind| kind.integer()).unwrap_or(PLAYING);
      if kind == CUSTOM {
         let emoji = activity
            .get("emoji")
            .and_then(|emoji| cache::text(&emoji, "name"))
            .filter(|name| name.chars().count() <= 2);
         let words = cache::text(&activity, "state");
         custom = match (emoji, words) {
            (Some(emoji), Some(words)) => Some(format!("{emoji} {words}")),
            (None, Some(words)) => Some(words),
            (Some(emoji), None) => Some(emoji),
            (None, None) => None,
         };
         continue;
      }
      let Some(name) = cache::text(&activity, "name") else {
         continue;
      };
      acts.push(Act {
         kind,
         name,
         details: cache::text(&activity, "details"),
         state: cache::text(&activity, "state"),
         started: stamp(&activity, "start"),
         url: cache::text(&activity, "url"),
      });
   }
   (acts, custom)
}

fn presence_of(json: &Value) -> Presence {
   let status = cache::text(json, "status").unwrap_or_default();
   if status == "offline" || status == "invisible" {
      return Presence {
         status,
         acts: Vec::new(),
         custom: None,
      };
   }
   let (acts, custom) = read_acts(json.get("activities"));
   Presence { status, acts, custom }
}

fn user_of(json: &Value) -> Option<u64> {
   cache::id(json, "user_id").or_else(|| json.get("user").as_ref().and_then(|user| cache::id(user, "id")))
}

fn read_one(json: &Value, seeding: bool, out: &mut Vec<Seen>) {
   let Some(user) = user_of(json) else {
      return;
   };
   if Some(user) == current_user() || !followed(user) {
      return;
   }
   if let Some(name) = json.get("user").as_ref().and_then(cache::name_in) {
      cache::learn_user(user, &name);
   }
   let after = presence_of(json);
   let before = PRESENCES.with_borrow(|known| known.get(&user).cloned());
   if before.as_ref() == Some(&after) {
      return;
   }
   PRESENCES.with_borrow_mut(|known| {
      if after.online() {
         if known.len() >= KEPT_LIMIT && !known.contains_key(&user) {
            known.clear();
         }
         known.insert(user, after.clone());
      } else {
         known.remove(&user);
      }
   });
   if before.is_none() && !after.online() {
      return;
   }
   out.push(Seen {
      user,
      before,
      after,
      seeding,
   });
}

fn read_friends(list: &Value) {
   let mut friends = HashSet::new();
   for relation in list.items() {
      if relation.get("type").and_then(|kind| kind.integer()) != Some(cache::FRIEND) {
         continue;
      }
      let user = relation.get("user");
      let Some(id) = cache::id(&relation, "id")
         .or_else(|| cache::id(&relation, "user_id"))
         .or_else(|| user.as_ref().and_then(|user| cache::id(user, "id")))
      else {
         continue;
      };
      if let Some(name) = user.as_ref().and_then(cache::name_in) {
         cache::learn_user(id, &name);
      }
      friends.insert(id);
   }
   FRIENDS.set(friends);
   FRIENDS_LOADED.set(true);
   PRESENCES.with_borrow_mut(|known| known.retain(|user, _| followed(*user)));
}

fn read_sessions(list: &Value) {
   let sessions = list.items();
   let chosen = sessions
      .iter()
      .find(|session| cache::text(session, "session_id").as_deref() == Some("all"))
      .or_else(|| sessions.first());
   let mine = chosen.map(presence_of);
   MINE.set(mine);
}

pub fn handle(event: &str, json: &Value) -> Vec<Seen> {
   let mut out = Vec::new();
   match event {
      "PRESENCE_UPDATE" => read_one(json, false, &mut out),
      "PRESENCES_REPLACE" => {
         for presence in json.items() {
            read_one(&presence, true, &mut out);
         }
         SEEDED.set(true);
      },
      "READY" => {
         if let Some(list) = json.get("relationships") {
            read_friends(&list);
         }
         if let Some(sessions) = json.get("sessions") {
            read_sessions(&sessions);
         }
         for presence in json.get("presences").map(|list| list.items()).unwrap_or_default() {
            read_one(&presence, true, &mut out);
         }
      },
      "READY_SUPPLEMENTAL" => {
         if let Some(friends) = json.get("merged_presences").and_then(|merged| merged.get("friends")) {
            for presence in friends.items() {
               read_one(&presence, true, &mut out);
            }
         }
         SEEDED.set(true);
      },
      "SESSIONS_REPLACE" => {
         if json.kind() == JsonKind::Array {
            read_sessions(json);
         }
      },
      "RELATIONSHIP_ADD" => {
         if json.get("type").and_then(|kind| kind.integer()) == Some(cache::FRIEND)
            && let Some(id) = cache::id(json, "id")
         {
            if let Some(name) = json.get("user").as_ref().and_then(cache::name_in) {
               cache::learn_user(id, &name);
            }
            FRIENDS.with_borrow_mut(|friends| friends.insert(id));
         }
      },
      "RELATIONSHIP_REMOVE" => {
         if let Some(id) = cache::id(json, "id") {
            FRIENDS.with_borrow_mut(|friends| friends.remove(&id));
         }
      },
      _ => {},
   }
   out
}

pub async fn load_friends() {
   if FRIENDS_LOADED.get() {
      return;
   }
   if let Some(friends) = cache::friends().await
      && !FRIENDS_LOADED.get()
   {
      FRIENDS.set(friends);
      FRIENDS_LOADED.set(true);
      PRESENCES.with_borrow_mut(|known| known.retain(|user, _| followed(*user)));
   }
}

pub fn is_friend(user: u64) -> bool {
   FRIENDS.with_borrow(|friends| friends.contains(&user))
}

pub fn friends() -> Vec<u64> {
   FRIENDS.with_borrow(|friends| friends.iter().copied().collect())
}

pub fn friends_loaded() -> bool {
   FRIENDS_LOADED.get()
}

pub fn of(user: u64) -> Option<Presence> {
   PRESENCES.with_borrow(|known| known.get(&user).cloned())
}

pub fn everyone() -> Vec<(u64, Presence)> {
   PRESENCES.with_borrow(|known| known.iter().map(|(user, presence)| (*user, presence.clone())).collect())
}

pub fn mine() -> Option<Presence> {
   MINE.with_borrow(Clone::clone)
}

pub fn seeded() -> bool {
   SEEDED.get()
}
