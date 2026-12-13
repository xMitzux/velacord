#![allow(dead_code)]

use std::collections::BTreeMap;

use crate::{
   cache,
   velacord::plugin::{
      entities::MessageFlags,
      gateway::Payload,
      json::{
         Kind as JsonKind,
         Value,
      },
   },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ping {
   Direct,
   Group,
   Mention,
   Reply,
   Everyone,
   Role,
   Plain,
}

impl Ping {
   pub const fn notifies(self) -> bool {
      !matches!(self, Self::Plain)
   }

   pub const fn personal(self) -> bool {
      matches!(self, Self::Direct | Self::Group | Self::Mention | Self::Reply)
   }
}

pub fn guild_of(json: &Value) -> Option<u64> {
   json.get("guild_id")
      .filter(|guild| guild.kind() != JsonKind::Null)
      .and_then(|guild| guild.unsigned())
}

pub fn author_of(json: &Value) -> Option<u64> {
   json.get("author").as_ref().and_then(|author| cache::id(author, "id"))
}

pub fn author_name(json: &Value) -> String {
   json.get("member")
      .and_then(|member| cache::text(&member, "nick"))
      .or_else(|| json.get("author").as_ref().and_then(cache::name_in))
      .unwrap_or_else(|| "Someone".to_owned())
}

pub fn from_bot(json: &Value) -> bool {
   json.get("author").as_ref().is_some_and(|author| cache::truthy(author, "bot"))
      || json.get("webhook_id").is_some_and(|hook| hook.kind() != JsonKind::Null)
}

fn ids(json: &Value, key: &str) -> Vec<u64> {
   json.get(key)
      .map(|list| {
         list.items()
            .iter()
            .filter_map(|item| item.unsigned().or_else(|| cache::id(item, "id")))
            .collect()
      })
      .unwrap_or_default()
}

pub fn mentions_me(json: &Value, me: u64) -> bool {
   ids(json, "mentions").contains(&me)
}

pub fn replies_to_me(json: &Value, me: u64) -> bool {
   json.get("referenced_message")
      .and_then(|message| message.get("author"))
      .and_then(|author| cache::id(&author, "id"))
      == Some(me)
}

pub fn role_mentions(json: &Value) -> Vec<u64> {
   ids(json, "mention_roles")
}

pub fn classify(json: &Value, me: u64) -> Ping {
   if guild_of(json).is_none() {
      return match json.get("channel_type").and_then(|kind| kind.integer()) {
         Some(cache::GROUP_DM) => Ping::Group,
         _ => Ping::Direct,
      };
   }
   if mentions_me(json, me) {
      return if replies_to_me(json, me) { Ping::Reply } else { Ping::Mention };
   }
   if cache::truthy(json, "mention_everyone") {
      return Ping::Everyone;
   }
   if !role_mentions(json).is_empty() {
      return Ping::Role;
   }
   Ping::Plain
}

pub fn silence(payload: &Payload) -> bool {
   let Some(message) = payload.message() else {
      return false;
   };
   message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS).is_ok()
}

pub fn already_silent(payload: &Payload) -> bool {
   payload
      .message()
      .is_some_and(|message| message.flags().contains(MessageFlags::SUPPRESS_NOTIFICATIONS))
}

pub fn preview(json: &Value, max: usize) -> String {
   let content = cache::text(json, "content").unwrap_or_default();
   let flat = content.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.is_empty() {
      let files = json.get("attachments").map(|list| list.items().len()).unwrap_or(0);
      if files > 0 {
         return cache::plural(files as u64, "file", "files");
      }
      if json.get("sticker_items").is_some_and(|list| !list.items().is_empty()) {
         return "a sticker".to_owned();
      }
      return "a message".to_owned();
   }
   if flat.chars().count() <= max {
      return flat;
   }
   let cut = flat.chars().take(max).collect::<String>();
   format!("{}\u{2026}", cut.trim_end())
}

#[derive(Default, Clone)]
pub struct Tally {
   pub total:  u64,
   pub people: BTreeMap<String, u64>,
   pub places: BTreeMap<String, u64>,
}

impl Tally {
   pub fn add_person(&mut self, name: &str) {
      self.total += 1;
      *self.people.entry(name.to_owned()).or_default() += 1;
   }

   pub fn add_place(&mut self, place: &str) {
      self.total += 1;
      *self.places.entry(place.to_owned()).or_default() += 1;
   }

   pub fn is_empty(&self) -> bool {
      self.total == 0
   }

   fn top(map: &BTreeMap<String, u64>, limit: usize) -> String {
      let mut list = map.iter().collect::<Vec<_>>();
      list.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
      let mut parts = list
         .iter()
         .take(limit)
         .map(|(name, count)| if **count > 1 { format!("{name} ({count})") } else { (*name).clone() })
         .collect::<Vec<_>>();
      let more = list.len().saturating_sub(limit);
      if more > 0 {
         parts.push(format!("{more} more"));
      }
      parts.join(", ")
   }

   pub fn summary(&self) -> String {
      let mut lines = Vec::new();
      if !self.people.is_empty() {
         lines.push(format!("Messages from {}.", Self::top(&self.people, 4)));
      }
      if !self.places.is_empty() {
         lines.push(format!("Mentions in {}.", Self::top(&self.places, 3)));
      }
      lines.join(" ")
   }
}
