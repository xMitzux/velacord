use std::collections::BTreeMap;

use velacord_sdk::{
   Tree,
   data::mark,
   events::Heard,
   names,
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

pub fn mentions_me(json: &Tree, me: u64) -> bool {
   json.people("mentions").contains(&me)
}

pub fn replies_to_me(json: &Tree, me: u64) -> bool {
   json
      .at("referenced_message")
      .and_then(|message| message.at("author"))
      .and_then(|author| author.id("id"))
      == Some(me)
}

pub fn role_mentions(json: &Tree) -> Vec<u64> {
   json.ids("mention_roles")
}

pub fn classify(json: &Tree, me: u64) -> Ping {
   if json.guild().is_none() {
      return match json.whole("channel_type") {
         Some(names::GROUP_CHAT) => Ping::Group,
         _ => Ping::Direct,
      };
   }
   if mentions_me(json, me) {
      return if replies_to_me(json, me) {
         Ping::Reply
      } else {
         Ping::Mention
      };
   }
   if json.yes("mention_everyone") {
      return Ping::Everyone;
   }
   if !role_mentions(json).is_empty() {
      return Ping::Role;
   }
   Ping::Plain
}

pub fn silence(payload: &Heard) -> bool {
   let Some(message) = payload.message() else {
      return false;
   };
   message.set_marks(message.marks() | mark::SILENT).is_ok()
}

pub fn already_silent(payload: &Heard) -> bool {
   payload
      .message()
      .is_some_and(|message| message.marked(mark::SILENT))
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
         .map(|(name, count)| {
            if **count > 1 {
               format!("{name} ({count})")
            } else {
               (*name).clone()
            }
         })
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
