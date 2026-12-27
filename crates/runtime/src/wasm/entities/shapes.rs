use std::borrow::Cow;

use serde_json::Value as Json;

use super::doc::{
   Entity,
   Hop,
};

type Path = Vec<Hop>;

fn joined(base: &[Hop], more: impl IntoIterator<Item = Hop>) -> Path {
   base.iter().cloned().chain(more).collect()
}

fn items(list: Option<&Json>) -> impl Iterator<Item = (usize, &Json)> {
   list
      .and_then(Json::as_array)
      .into_iter()
      .flatten()
      .enumerate()
}

fn objects(list: Option<&Json>, base: &[Hop], found: &mut Vec<Path>) {
   let whole = items(list).filter(|(_, item)| item.is_object());
   found.extend(whole.map(|(at, _)| joined(base, [Hop::Item(at)])));
}

fn wrapped(list: Option<&Json>, name: &'static str, base: &[Hop], found: &mut Vec<Path>) {
   let inside = items(list).filter(|(_, item)| item.get(name).is_some_and(Json::is_object));
   found.extend(inside.map(|(at, _)| joined(base, [Hop::Item(at), Hop::field(name)])));
}

fn grouped(list: Option<&Json>, base: &[Hop], found: &mut Vec<Path>) {
   for (at, item) in items(list) {
      let here = joined(base, [Hop::Item(at)]);
      if item.is_array() {
         objects(Some(item), &here, found);
      } else if item.is_object() {
         found.push(here);
      }
   }
}

fn message_paths(json: &Json) -> Vec<Path> {
   const MESSAGES: Hop = Hop::field("messages");
   let mut found = Vec::new();
   let Some(object) = json.as_object() else {
      grouped(Some(json), &[], &mut found);
      return found;
   };
   let list = |name| object.get(name).filter(|value| value.is_array());
   if let Some(messages) = list("messages") {
      grouped(Some(messages), &[MESSAGES], &mut found);
   } else if let Some(pins) = list("items") {
      wrapped(Some(pins), "message", &[Hop::field("items")], &mut found);
   } else if let Some(tabs) = object.get("tabs").and_then(Json::as_object) {
      for (name, tab) in tabs {
         let base = [
            Hop::field("tabs"),
            Hop::Field(Cow::Owned(name.clone())),
            MESSAGES,
         ];
         grouped(tab.get("messages"), &base, &mut found);
      }
   } else {
      found.push(Vec::new());
   }
   found
}

fn channel_paths(json: &Json, event: &str) -> Vec<Path> {
   const CHANNELS: Hop = Hop::field("channels");
   let mut found = Vec::new();
   match event {
      "READY" => {
         for (at, guild) in items(json.get("guilds")) {
            let base = [Hop::field("guilds"), Hop::Item(at), CHANNELS];
            objects(guild.get("channels"), &base, &mut found);
         }
         objects(
            json.get("private_channels"),
            &[Hop::field("private_channels")],
            &mut found,
         );
      },
      "GUILD_CREATE" => objects(json.get("channels"), &[CHANNELS], &mut found),
      "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "THREAD_CREATE" | "THREAD_UPDATE" => {
         found.push(Vec::new())
      },
      _ => {},
   }
   found
}

impl Entity {
   fn all(&self, find: impl FnOnce(&Json) -> Vec<Path>) -> Vec<Self> {
      let paths = self.read(|json| Some(find(json))).unwrap_or_default();
      paths.into_iter().map(|path| self.below(path)).collect()
   }

   pub(crate) fn messages(&self) -> Vec<Self> {
      self.all(message_paths)
   }

   pub(crate) fn channels(&self, event: &str) -> Vec<Self> {
      self.all(|json| channel_paths(json, event))
   }

   pub(crate) fn list(&self, name: &'static str) -> Vec<Self> {
      self.all(|json| {
         let mut found = Vec::new();
         objects(json.get(name), &[Hop::field(name)], &mut found);
         found
      })
   }

   pub(crate) fn list_inside(&self, name: &'static str, inside: &'static str) -> Vec<Self> {
      self.all(|json| {
         let mut found = Vec::new();
         wrapped(json.get(name), inside, &[Hop::field(name)], &mut found);
         found
      })
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   fn ids(entities: &[Entity]) -> Vec<u64> {
      entities
         .iter()
         .map(|entity| entity.read(|json| json.get("id")?.as_u64()).unwrap_or(0))
         .collect()
   }

   fn messages(json: Json) -> Vec<u64> {
      ids(&Entity::seen(json).messages())
   }

   #[test]
   fn messages_are_found_in_every_answer_discord_gives() {
      assert_eq!(messages(json!([{ "id": 1 }, null, { "id": 2 }])), [1, 2]);
      assert_eq!(
         messages(json!({ "messages": [[{ "id": 3 }, 7, { "id": 4 }], { "id": 5 }] })),
         [3, 4, 5]
      );
      assert_eq!(
         messages(json!({ "items": [{ "message": { "id": 6 } }, { "message": 1 }, {}] })),
         [6]
      );
      assert_eq!(
         messages(
            json!({ "tabs": { "a": { "messages": [[{ "id": 7 }]] }, "b": {}, "c": { "messages": [{ "id": 8 }] } } })
         ),
         [7, 8]
      );
      assert_eq!(messages(json!({ "id": 9 })), [9]);
      assert_eq!(messages(json!("text")), [0; 0]);
      assert_eq!(messages(json!(null)), [0; 0]);
   }

   #[test]
   fn a_list_that_is_no_list_does_not_hide_the_message() {
      assert_eq!(messages(json!({ "id": 1, "messages": 5 })), [1]);
      assert_eq!(messages(json!({ "id": 1, "tabs": [] })), [1]);
   }

   #[test]
   fn channels_come_from_the_start_event_and_from_single_ones() {
      let ready = Entity::seen(json!({
         "guilds": [{ "channels": [{ "id": 1 }, 2] }, {}, { "channels": [{ "id": 3 }] }],
         "private_channels": [{ "id": 4 }],
      }));
      assert_eq!(ids(&ready.channels("READY")), [1, 3, 4]);
      assert_eq!(
         ids(&Entity::seen(json!({ "channels": [{ "id": 5 }] })).channels("GUILD_CREATE")),
         [5]
      );
      assert_eq!(
         ids(&Entity::seen(json!({ "id": 6 })).channels("THREAD_UPDATE")),
         [6]
      );
      assert!(ready.channels("MESSAGE_CREATE").is_empty());
   }
}
