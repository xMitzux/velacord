use serde_json::Value as Json;

use super::{
   doc::Entity,
   path::Ways,
   way::Spot,
};

fn items(list: &Json) -> impl Iterator<Item = (usize, &Json)> {
   list.as_array().into_iter().flatten().enumerate()
}

fn grouped(list: &Json, spot: &Spot<'_>, found: &mut Ways) {
   for (at, item) in items(list) {
      let here = spot.item(at);
      if item.is_object() {
         found.push(here.way());
      }
      let inside = items(item).filter(|(_, item)| item.is_object());
      found.extend(inside.map(|(at, _)| here.item(at).way()));
   }
}

fn messages(json: &Json, spot: &Spot<'_>) -> Ways {
   let mut found = Vec::new();
   let Some(object) = json.as_object() else {
      grouped(json, spot, &mut found);
      return found;
   };
   let list = |name| object.get(name).filter(|value| value.is_array());
   if let Some(messages) = list("messages") {
      grouped(messages, &spot.field("messages"), &mut found);
   } else if let Some(pins) = list("items") {
      let spot = spot.field("items");
      for (at, pin) in items(pins) {
         if pin.get("message").is_some_and(Json::is_object) {
            found.push(spot.item(at).field("message").way());
         }
      }
   } else if let Some(tabs) = object.get("tabs").and_then(Json::as_object) {
      let spot = spot.field("tabs");
      for (name, tab) in tabs {
         if let Some(messages) = tab.get("messages") {
            grouped(messages, &spot.field(name).field("messages"), &mut found);
         }
      }
   } else {
      found.push(spot.way());
   }
   found
}

impl Entity {
   pub(crate) fn messages(&self) -> Vec<Self> {
      self.found(messages)
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   fn found(json: Json) -> Vec<u64> {
      let messages = Entity::owned(json).messages();
      let ids = messages
         .iter()
         .map(|message| message.read_at("id", Json::as_u64));
      ids.map(Option::unwrap_or_default).collect()
   }

   #[test]
   fn messages_are_found_in_every_answer_discord_gives() {
      assert_eq!(found(json!([{ "id": 1 }, null, { "id": 2 }])), [1, 2]);
      assert_eq!(
         found(json!({ "messages": [[{ "id": 3 }, 7, { "id": 4 }], { "id": 5 }] })),
         [3, 4, 5]
      );
      assert_eq!(
         found(json!({ "items": [{ "message": { "id": 6 } }, { "message": 1 }, {}] })),
         [6]
      );
      assert_eq!(
         found(
            json!({ "tabs": { "a": { "messages": [[{ "id": 7 }]] }, "b": {}, "c": { "messages": [{ "id": 8 }] } } })
         ),
         [7, 8]
      );
      assert_eq!(found(json!({ "id": 9 })), [9]);
      assert_eq!(found(json!("text")), [0; 0]);
      assert_eq!(found(json!(null)), [0; 0]);
   }

   #[test]
   fn a_list_that_is_no_list_does_not_hide_the_message() {
      assert_eq!(found(json!({ "id": 1, "messages": 5 })), [1]);
      assert_eq!(found(json!({ "id": 1, "tabs": [] })), [1]);
   }
}
