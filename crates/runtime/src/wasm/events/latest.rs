use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   sync::Mutex,
};

use serde_json::{
   Value as Json,
   json,
};

use crate::wasm::lock;

const PRESENCES: usize = 2000;
const VOICES: usize = 4000;

static LATEST: Mutex<Latest> = Mutex::new(Latest::new());

struct Latest {
   presences: BTreeMap<String, Box<str>>,
   voices:    BTreeMap<Spot, Option<Box<str>>>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Spot {
   guild: Option<String>,
   user:  String,
}

#[derive(Default)]
struct Moves<'latest> {
   users: BTreeSet<&'latest str>,
   here:  Vec<Json>,
}

fn id(json: &Json) -> Option<String> {
   match json {
      Json::String(id) => Some(id.clone()),
      Json::Number(id) => Some(id.to_string()),
      _ => None,
   }
}

fn person_in(json: &Json) -> Option<String> {
   json
      .pointer("/user/id")
      .or_else(|| json.get("user_id"))
      .and_then(id)
}

fn keep_newest<K: Ord, V>(kept: &mut BTreeMap<K, V>, most: usize, key: K, value: V) {
   if kept.len() < most || kept.contains_key(&key) {
      kept.insert(key, value);
   }
}

impl Latest {
   const fn new() -> Self {
      Self {
         presences: BTreeMap::new(),
         voices:    BTreeMap::new(),
      }
   }

   fn presence(&mut self, mut presence: Json) {
      let Some(user) = person_in(&presence) else {
         return;
      };
      if let Some(fields) = presence.as_object_mut() {
         fields.insert("user_id".to_owned(), Json::from(user.as_str()));
      }
      keep_newest(
         &mut self.presences,
         PRESENCES,
         user,
         presence.to_string().into(),
      );
   }

   fn voice(&mut self, state: &Json) {
      let Some(user) = person_in(state) else {
         return;
      };
      let guild = state.get("guild_id").and_then(id);
      let inside = state.get("channel_id").and_then(id).is_some();
      let state = inside.then(|| state.to_string().into());
      keep_newest(&mut self.voices, VOICES, Spot { guild, user }, state);
   }

   fn update(&self, ready: &mut Json) {
      self.update_friends(ready);
      self.update_calls(ready);
   }

   fn update_friends(&self, ready: &mut Json) {
      let friends = ready
         .pointer_mut("/merged_presences/friends")
         .and_then(Json::as_array_mut);
      let Some(friends) = friends.filter(|_| !self.presences.is_empty()) else {
         return;
      };
      friends
         .retain(|friend| person_in(friend).is_none_or(|user| !self.presences.contains_key(&user)));
      let newer = self
         .presences
         .values()
         .filter_map(|text| serde_json::from_str(text).ok());
      friends.extend(newer);
   }

   fn moves(&self) -> BTreeMap<Option<String>, Moves<'_>> {
      let mut moves = BTreeMap::<_, Moves<'_>>::new();
      for (spot, state) in &self.voices {
         let guild = moves.entry(spot.guild.clone()).or_default();
         guild.users.insert(&spot.user);
         guild.here.extend(
            state
               .as_ref()
               .and_then(|state| serde_json::from_str::<Json>(state).ok()),
         );
      }
      moves
   }

   fn update_calls(&self, ready: &mut Json) {
      let mut moves = self.moves();
      let private = moves.remove(&None);
      let Some(guilds) = ready.get_mut("guilds").and_then(Json::as_array_mut) else {
         return;
      };
      for guild in &mut *guilds {
         let moved = guild
            .get("id")
            .and_then(id)
            .and_then(|id| moves.remove(&Some(id)));
         let (Some(moved), Some(fields)) = (moved, guild.as_object_mut()) else {
            continue;
         };
         let states = fields.entry("voice_states").or_insert_with(|| json!([]));
         if let Some(states) = states.as_array_mut() {
            states.retain(|state| {
               person_in(state).is_none_or(|user| !moved.users.contains(user.as_str()))
            });
            states.extend(moved.here);
         }
      }
      let elsewhere = moves
         .into_iter()
         .filter(|(_, moved)| !moved.here.is_empty());
      guilds.extend(elsewhere.map(|(id, moved)| json!({ "id": id, "voice_states": moved.here })));
      let calls = private.map_or_else(Vec::new, |moved| moved.here);
      if !calls.is_empty()
         && let Some(fields) = ready.as_object_mut()
      {
         fields.insert("voice_states".to_owned(), Json::Array(calls));
      }
   }
}

pub(super) fn presence(presence: Json) {
   lock(&LATEST).presence(presence);
}

pub(super) fn voice(state: &Json) {
   lock(&LATEST).voice(state);
}

pub(super) fn start_over() {
   *lock(&LATEST) = Latest::new();
}

pub(super) fn update(ready: &mut Json) {
   lock(&LATEST).update(ready);
}

#[cfg(test)]
mod tests {
   use super::*;

   fn names(states: &Json) -> Vec<&str> {
      states
         .as_array()
         .unwrap()
         .iter()
         .map(|state| state["user_id"].as_str().unwrap())
         .collect()
   }

   #[test]
   fn without_news_nothing_changes() {
      let ready = json!({ "guilds": [{ "id": "1" }], "merged_presences": { "friends": [{ "user_id": "5" }] } });
      let mut same = ready.clone();
      Latest::new().update(&mut same);
      assert_eq!(same, ready);
   }

   #[test]
   fn a_friend_appears_once_with_the_newest_status() {
      let mut latest = Latest::new();
      latest.presence(json!({ "user": { "id": "7" }, "status": "idle" }));
      latest.presence(json!({ "user": { "id": "7" }, "status": "dnd" }));
      latest.presence(json!({ "user_id": 9, "status": "online" }));
      latest.presence(json!({ "status": "nobody" }));
      let mut ready = json!({ "merged_presences": { "friends": [
         { "user_id": "7", "status": "online" },
         { "user_id": "8", "status": "online" },
      ] } });
      latest.update(&mut ready);
      let friends = &ready["merged_presences"]["friends"];
      assert_eq!(names(friends), ["8", "7", "9"]);
      assert_eq!(friends[1]["status"], "dnd");
   }

   #[test]
   fn calls_follow_who_came_moved_and_left() {
      let mut latest = Latest::new();
      for state in [
         json!({ "guild_id": "1", "user_id": "a", "channel_id": "11" }),
         json!({ "guild_id": "1", "user_id": "a", "channel_id": "12" }),
         json!({ "guild_id": "1", "user_id": "b", "channel_id": null }),
         json!({ "guild_id": "2", "user_id": "c", "channel_id": "21" }),
         json!({ "guild_id": "3", "user_id": "d", "channel_id": "31" }),
         json!({ "guild_id": "4", "user_id": "d", "channel_id": null }),
         json!({ "user_id": "e", "channel_id": "90" }),
         json!({ "user_id": "f", "channel_id": null }),
      ] {
         latest.voice(&state);
      }
      let mut ready = json!({ "guilds": [
         { "id": "1", "voice_states": [
            { "user_id": "a", "channel_id": "10" },
            { "user_id": "b", "channel_id": "10" },
            { "user_id": "z", "channel_id": "10" },
         ] },
         { "id": "2" },
      ] });
      latest.update(&mut ready);
      let guilds = ready["guilds"].as_array().unwrap();
      assert_eq!(names(&guilds[0]["voice_states"]), ["z", "a"]);
      assert_eq!(guilds[0]["voice_states"][1]["channel_id"], "12");
      assert_eq!(names(&guilds[1]["voice_states"]), ["c"]);
      assert_eq!(guilds[2]["id"], "3");
      assert_eq!(
         guilds.len(),
         3,
         "a server where nobody is left is not added"
      );
      assert_eq!(names(&ready["voice_states"]), ["e"]);
   }

   #[test]
   fn a_full_list_only_takes_people_it_already_knows() {
      let mut kept = BTreeMap::from([(1, "old"), (2, "old")]);
      keep_newest(&mut kept, 2, 3, "new");
      keep_newest(&mut kept, 2, 1, "new");
      assert_eq!(kept, BTreeMap::from([(1, "new"), (2, "old")]));
   }
}
