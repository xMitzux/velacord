use std::collections::{
   HashMap,
   VecDeque,
};

use crate::velacord::plugin::{
   entities::Message,
   json::Value,
};

const MOST_KNOWN: usize = 5000;
const MENTIONS: &str = "mentions";

#[derive(Default)]
pub struct People {
   profiles: HashMap<u64, String>,
   order:    VecDeque<u64>,
}

fn id_of(person: &Value) -> Option<u64> {
   person.get("id")?.text()?.parse().ok()
}

fn named_in(message: &Value) -> Vec<Value> {
   message
      .get(MENTIONS)
      .map(|mentions| mentions.items())
      .unwrap_or_default()
}

impl People {
   pub fn learn(&mut self, person: &Value) -> Option<u64> {
      let id = id_of(person)?;
      if self.profiles.insert(id, person.to_text()).is_none() {
         self.order.push_back(id);
      }
      if self.order.len() > MOST_KNOWN
         && let Some(oldest) = self.order.pop_front()
      {
         self.profiles.remove(&oldest);
      }
      Some(id)
   }

   pub fn learn_from(&mut self, message: &Message) {
      let json = message.json();
      if json.get("webhook_id").is_none()
         && let Some(author) = json.get("author")
      {
         self.learn(&author);
      }
      for person in named_in(&json) {
         self.learn(&person);
      }
   }

   pub fn add_names(&self, message: &Message, ids: &[u64]) -> bool {
      let added = ids
         .iter()
         .filter_map(|id| self.profiles.get(id).cloned())
         .collect::<Vec<_>>();
      if added.is_empty() {
         return true;
      }
      let json = message.json();
      let mut all = named_in(&json)
         .iter()
         .map(Value::to_text)
         .collect::<Vec<_>>();
      all.extend(added);
      json.set(MENTIONS, &format!("[{}]", all.join(",")))
   }

   pub fn knows(&self, id: u64) -> bool {
      self.profiles.contains_key(&id)
   }
}

fn mentioned_at(text: &str) -> Option<u64> {
   let (inside, _) = text.strip_prefix("<@")?.split_once('>')?;
   let digits = inside.strip_prefix('!').unwrap_or(inside);
   let is_id = digits.bytes().all(|digit| digit.is_ascii_digit());
   is_id.then(|| digits.parse().ok())?
}

fn ids_in(content: &str) -> Vec<u64> {
   let mut ids = Vec::new();
   for (at, _) in content.match_indices("<@") {
      if let Some(id) = mentioned_at(&content[at..])
         && !ids.contains(&id)
      {
         ids.push(id);
      }
   }
   ids
}

pub fn nameless_in(message: &Message) -> Vec<u64> {
   let mut ids = ids_in(&message.content().unwrap_or_default());
   if ids.is_empty() {
      return ids;
   }
   let named = named_in(&message.json())
      .iter()
      .filter_map(id_of)
      .collect::<Vec<_>>();
   ids.retain(|id| !named.contains(id));
   ids
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn finds_people_once_and_no_roles() {
      assert_eq!(ids_in("<@12> hi <@!34> <@&56> <@12> <@me> <@+9> <@78"), [12, 34]);
   }
}
