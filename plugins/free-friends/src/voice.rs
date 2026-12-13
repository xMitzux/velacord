#![allow(dead_code)]

use std::{
   cell::RefCell,
   collections::HashMap,
};

use crate::{
   cache,
   velacord::plugin::{
      host::now,
      json::{
         Kind as JsonKind,
         Value,
      },
   },
};

pub const EVENTS: [&str; 9] = [
   "VOICE_STATE_UPDATE",
   "VOICE_STATE_UPDATE_BATCH",
   "PASSIVE_UPDATE_V2",
   "READY",
   "READY_SUPPLEMENTAL",
   "GUILD_CREATE",
   "GUILD_DELETE",
   "CALL_CREATE",
   "CALL_DELETE",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Voice {
   pub channel: u64,
   pub guild:   Option<u64>,
   pub mute:    bool,
   pub deaf:    bool,
   pub stream:  bool,
   pub video:   bool,
   pub since:   u64,
}

impl Voice {
   pub fn same_state(&self, other: &Self) -> bool {
      self.channel == other.channel
         && self.mute == other.mute
         && self.deaf == other.deaf
         && self.stream == other.stream
         && self.video == other.video
   }
}

#[derive(Clone, Copy, Debug)]
pub struct Change {
   pub user:    u64,
   pub before:  Option<Voice>,
   pub after:   Option<Voice>,
   pub seeding: bool,
}

impl Change {
   pub fn joined(&self) -> Option<u64> {
      match (self.before, self.after) {
         (None, Some(after)) => Some(after.channel),
         (Some(before), Some(after)) if before.channel != after.channel => Some(after.channel),
         _ => None,
      }
   }

   pub fn left(&self) -> Option<u64> {
      match (self.before, self.after) {
         (Some(before), None) => Some(before.channel),
         (Some(before), Some(after)) if before.channel != after.channel => Some(before.channel),
         _ => None,
      }
   }

   pub fn started_stream(&self) -> bool {
      self.after.is_some_and(|after| after.stream)
         && !self
            .before
            .is_some_and(|before| before.stream && Some(before.channel) == self.after.map(|after| after.channel))
   }

   pub fn stopped_stream(&self) -> bool {
      self.before.is_some_and(|before| before.stream)
         && !self
            .after
            .is_some_and(|after| after.stream && Some(after.channel) == self.before.map(|before| before.channel))
   }
}

thread_local! {
   static LIVE: RefCell<HashMap<u64, Voice>> = RefCell::default();
}

fn voice_of(state: &Value, guild: Option<u64>, since: u64) -> Option<Voice> {
   Some(Voice {
      channel: cache::id(state, "channel_id")?,
      guild: cache::id(state, "guild_id").or(guild),
      mute: cache::truthy(state, "self_mute") || cache::truthy(state, "mute"),
      deaf: cache::truthy(state, "self_deaf") || cache::truthy(state, "deaf"),
      stream: cache::truthy(state, "self_stream"),
      video: cache::truthy(state, "self_video"),
      since,
   })
}

fn learn_name(user: u64, state: &Value) {
   let name = state.get("member").and_then(|member| {
      cache::text(&member, "nick").or_else(|| member.get("user").as_ref().and_then(cache::name_in))
   });
   if let Some(name) = name {
      cache::learn_user(user, &name);
   }
}

fn set(user: u64, next: Option<Voice>, seeding: bool, changes: &mut Vec<Change>) {
   let before = LIVE.with_borrow(|live| live.get(&user).copied());
   let after = match (before, next) {
      (Some(before), Some(mut next)) if before.channel == next.channel => {
         next.since = before.since;
         Some(next)
      },
      (_, next) => next,
   };
   match (before, after) {
      (None, None) => return,
      (Some(before), Some(after)) if before.same_state(&after) => return,
      _ => {},
   }
   LIVE.with_borrow_mut(|live| {
      match after {
         Some(after) => live.insert(user, after),
         None => live.remove(&user),
      };
   });
   changes.push(Change {
      user,
      before,
      after,
      seeding,
   });
}

fn apply_state(state: &Value, guild: Option<u64>, seeding: bool, changes: &mut Vec<Change>) {
   let Some(user) = cache::id(state, "user_id") else {
      return;
   };
   learn_name(user, state);
   set(user, voice_of(state, guild, now()), seeding, changes);
}

fn seed_guild(guild: u64, states: &[Value], changes: &mut Vec<Change>) {
   let mut present = Vec::new();
   for state in states {
      if let Some(user) = cache::id(state, "user_id") {
         present.push(user);
      }
      apply_state(state, Some(guild), true, changes);
   }
   let gone = LIVE.with_borrow(|live| {
      live.iter()
         .filter(|(user, voice)| voice.guild == Some(guild) && !present.contains(user))
         .map(|(user, _)| *user)
         .collect::<Vec<_>>()
   });
   for user in gone {
      set(user, None, true, changes);
   }
}

fn seed_guilds(list: &Value, changes: &mut Vec<Change>) {
   for guild in list.items() {
      let Some(id) = cache::id(&guild, "id").or_else(|| guild.get("properties").as_ref().and_then(|props| cache::id(props, "id"))) else {
         continue;
      };
      if let Some(states) = guild.get("voice_states") {
         seed_guild(id, &states.items(), changes);
      }
   }
}

pub fn handle(event: &str, json: &Value) -> Vec<Change> {
   let mut changes = Vec::new();
   match event {
      "VOICE_STATE_UPDATE" => apply_state(json, None, false, &mut changes),
      "VOICE_STATE_UPDATE_BATCH" => {
         let list = if json.kind() == JsonKind::Array {
            json.items()
         } else {
            json.get("voice_states").map(|list| list.items()).unwrap_or_default()
         };
         for state in list {
            apply_state(&state, None, false, &mut changes);
         }
      },
      "PASSIVE_UPDATE_V2" => {
         let guild = cache::id(json, "guild_id");
         for state in json.get("updated_voice_states").map(|list| list.items()).unwrap_or_default() {
            apply_state(&state, guild, false, &mut changes);
         }
         for user in json
            .get("removed_voice_states")
            .map(|list| list.items())
            .unwrap_or_default()
            .iter()
            .filter_map(Value::unsigned)
         {
            let here = LIVE.with_borrow(|live| live.get(&user).is_some_and(|voice| voice.guild == guild));
            if here {
               set(user, None, false, &mut changes);
            }
         }
      },
      "READY" => {
         let everyone = LIVE.with_borrow(|live| live.keys().copied().collect::<Vec<_>>());
         for user in everyone {
            set(user, None, true, &mut changes);
         }
         if let Some(guilds) = json.get("guilds") {
            seed_guilds(&guilds, &mut changes);
         }
      },
      "READY_SUPPLEMENTAL" => {
         if let Some(guilds) = json.get("guilds") {
            seed_guilds(&guilds, &mut changes);
         }
      },
      "GUILD_CREATE" => {
         if let Some(guild) = cache::id(json, "id") {
            let states = json.get("voice_states").map(|list| list.items()).unwrap_or_default();
            seed_guild(guild, &states, &mut changes);
         }
      },
      "GUILD_DELETE" => {
         if let Some(guild) = cache::id(json, "id") {
            seed_guild(guild, &[], &mut changes);
         }
      },
      "CALL_CREATE" => {
         let channel = cache::id(json, "channel_id");
         for state in json.get("voice_states").map(|list| list.items()).unwrap_or_default() {
            if let Some(user) = cache::id(&state, "user_id") {
               learn_name(user, &state);
               let mut voice = voice_of(&state, None, now());
               if let (Some(voice), Some(channel)) = (voice.as_mut(), channel) {
                  voice.channel = channel;
               }
               set(user, voice, true, &mut changes);
            }
         }
      },
      "CALL_DELETE" => {
         if let Some(channel) = cache::id(json, "channel_id") {
            let gone = LIVE.with_borrow(|live| {
               live.iter()
                  .filter(|(_, voice)| voice.channel == channel && voice.guild.is_none())
                  .map(|(user, _)| *user)
                  .collect::<Vec<_>>()
            });
            for user in gone {
               set(user, None, false, &mut changes);
            }
         }
      },
      _ => {},
   }
   changes
}

pub fn of(user: u64) -> Option<Voice> {
   LIVE.with_borrow(|live| live.get(&user).copied())
}

pub fn in_channel(channel: u64) -> Vec<(u64, Voice)> {
   let mut found = LIVE.with_borrow(|live| {
      live.iter()
         .filter(|(_, voice)| voice.channel == channel)
         .map(|(user, voice)| (*user, *voice))
         .collect::<Vec<_>>()
   });
   found.sort_by_key(|(_, voice)| voice.since);
   found
}

pub fn everyone() -> Vec<(u64, Voice)> {
   LIVE.with_borrow(|live| live.iter().map(|(user, voice)| (*user, *voice)).collect())
}

pub fn count_in(channel: u64) -> usize {
   LIVE.with_borrow(|live| live.values().filter(|voice| voice.channel == channel).count())
}

pub fn count_in_guild(guild: u64) -> usize {
   LIVE.with_borrow(|live| live.values().filter(|voice| voice.guild == Some(guild)).count())
}

pub fn clear() {
   LIVE.with_borrow_mut(HashMap::clear);
}

pub fn net(changes: Vec<Change>) -> Vec<Change> {
   let mut merged: Vec<Change> = Vec::new();
   for change in changes {
      match merged.iter_mut().find(|known| known.user == change.user) {
         Some(known) => {
            known.after = change.after;
            known.seeding = known.seeding && change.seeding;
         },
         None => merged.push(change),
      }
   }
   merged.retain(|change| match (change.before, change.after) {
      (None, None) => false,
      (Some(before), Some(after)) => !before.same_state(&after),
      _ => true,
   });
   merged
}
