use std::borrow::Cow;

use serde_json::Value as Json;
use wasmtime::component::Resource;

use crate::wasm::{
   Guest,
   bindings::velacord::plugin::json::{
      Host,
      HostValue,
      Kind,
   },
   entities::{
      Doc,
      Entity,
      Lease,
      Step,
      snowflake,
   },
};

impl Guest {
   fn scalar<R>(
      &self,
      value: &Resource<Entity>,
      read: impl FnOnce(&Json) -> Option<R>,
   ) -> Option<R> {
      self.table.get(value).ok()?.read(read)
   }
}

impl Host for Guest {}

impl HostValue for Guest {
   fn parse(&mut self, text: String) -> Option<Resource<Entity>> {
      let parsed = serde_json::from_str::<Json>(&text).ok()?;
      self.give_one(Some(Lease::new(&Doc::shared(parsed), true).root()))
   }

   fn kind(&mut self, value: Resource<Entity>) -> Kind {
      self
         .scalar(&value, |json| {
            Some(match json {
               Json::Null => Kind::Null,
               Json::Bool(_) => Kind::Boolean,
               Json::Number(_) => Kind::Number,
               Json::String(_) => Kind::Text,
               Json::Array(_) => Kind::Array,
               Json::Object(_) => Kind::Object,
            })
         })
         .unwrap_or(Kind::Null)
   }

   fn get(&mut self, value: Resource<Entity>, key: String) -> Option<Resource<Entity>> {
      let child = self
         .table
         .get(&value)
         .ok()
         .and_then(|value| value.existing(Step::Key(Cow::Owned(key))));
      self.give_one(child)
   }

   fn fields(
      &mut self,
      value: Resource<Entity>,
      keys: Vec<String>,
   ) -> Vec<Option<Resource<Entity>>> {
      let parent = self.table.get(&value).ok().cloned();
      keys
         .into_iter()
         .map(|key| {
            let child = parent
               .as_ref()
               .and_then(|parent| parent.existing(Step::Key(Cow::Owned(key))));
            self.give_one(child)
         })
         .collect()
   }

   fn items(&mut self, value: Resource<Entity>) -> Vec<Resource<Entity>> {
      let items = self.table.get(&value).map_or_else(
         |_| Vec::new(),
         |value| {
            let count = value
               .read(|json| json.as_array().map(Vec::len))
               .unwrap_or(0);
            (0..count)
               .map(|index| value.child(Step::Index(index)))
               .collect()
         },
      );
      self.give(items)
   }

   fn entries(&mut self, value: Resource<Entity>) -> Vec<(String, Resource<Entity>)> {
      let entries = self.table.get(&value).map_or_else(
         |_| Vec::new(),
         |value| {
            value
               .read(|json| Some(json.as_object()?.keys().cloned().collect::<Vec<_>>()))
               .unwrap_or_default()
               .into_iter()
               .map(|key| {
                  let child = value.child(Step::Key(Cow::Owned(key.clone())));
                  (key, child)
               })
               .collect::<Vec<_>>()
         },
      );
      entries
         .into_iter()
         .filter_map(|(key, child)| Some((key, self.table.push(child).ok()?)))
         .collect()
   }

   fn boolean(&mut self, value: Resource<Entity>) -> Option<bool> {
      self.scalar(&value, Json::as_bool)
   }

   fn number(&mut self, value: Resource<Entity>) -> Option<f64> {
      self.scalar(&value, Json::as_f64)
   }

   fn integer(&mut self, value: Resource<Entity>) -> Option<i64> {
      self.scalar(&value, |json| {
         match json {
            Json::String(text) => text.parse().ok(),
            _ => json.as_i64(),
         }
      })
   }

   fn unsigned(&mut self, value: Resource<Entity>) -> Option<u64> {
      self.scalar(&value, snowflake)
   }

   fn text(&mut self, value: Resource<Entity>) -> Option<String> {
      self.scalar(&value, |json| json.as_str().map(str::to_owned))
   }

   fn to_pretty_text(&mut self, value: Resource<Entity>) -> String {
      self
         .scalar(&value, |json| serde_json::to_string_pretty(json).ok())
         .unwrap_or_default()
   }

   fn to_text(&mut self, value: Resource<Entity>) -> String {
      self
         .scalar(&value, |json| Some(json.to_string()))
         .unwrap_or_default()
   }

   fn set(&mut self, value: Resource<Entity>, key: String, json: String) -> bool {
      let Ok(parsed) = serde_json::from_str::<Json>(&json) else {
         return false;
      };
      self.table.get(&value).is_ok_and(|value| {
         value
            .edit(|object| {
               object.insert(key, parsed);
            })
            .is_ok()
      })
   }

   fn remove(&mut self, value: Resource<Entity>, key: String) -> bool {
      self.table.get(&value).is_ok_and(|value| {
         value
            .edit_value(|json| json.as_object_mut()?.remove(&key))
            .is_ok()
      })
   }

   fn remove_deep(
      &mut self,
      value: Resource<Entity>,
      keys: Vec<String>,
      keep: Option<u64>,
   ) -> bool {
      let Ok(value) = self.table.get(&value) else {
         return false;
      };
      value
         .edit_value(|json| strip_deep(json, &keys, keep, None, Strip::Remove).then_some(true))
         .unwrap_or(false)
   }

   fn clear_deep(
      &mut self,
      value: Resource<Entity>,
      keys: Vec<String>,
      keep: Option<u64>,
   ) -> bool {
      let Ok(value) = self.table.get(&value) else {
         return false;
      };
      value
         .edit_value(|json| strip_deep(json, &keys, keep, None, Strip::Clear).then_some(true))
         .unwrap_or(false)
   }

   fn drop(&mut self, value: Resource<Entity>) -> wasmtime::Result<()> {
      self.table.delete(value)?;
      Ok(())
   }
}

#[derive(Clone, Copy)]
enum Strip {
   Remove,
   Clear,
}

impl Strip {
   fn apply(self, object: &mut serde_json::Map<String, Json>, key: &str) -> bool {
      match self {
         Self::Remove => object.remove(key).is_some(),
         Self::Clear => {
            object
               .get_mut(key)
               .filter(|value| !value.is_null())
               .map(Json::take)
               .is_some()
         },
      }
   }
}

fn strip_deep(json: &mut Json, keys: &[String], keep: Option<u64>, parent: Option<u64>, how: Strip) -> bool {
   match json {
      Json::Array(items) => {
         items.iter_mut().fold(false, |changed, item| {
            strip_deep(item, keys, keep, parent, how) | changed
         })
      },
      Json::Object(object) => {
         let owner = object
            .get("user")
            .and_then(|user| user.get("id"))
            .or_else(|| object.get("id"))
            .and_then(snowflake)
            .or(parent);
         let mut changed = false;
         if keep.is_none() || owner != keep {
            for key in keys {
               changed |= how.apply(object, key);
            }
         }
         object.values_mut().fold(changed, |changed, child| {
            strip_deep(child, keys, keep, owner, how) | changed
         })
      },
      _ => false,
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::{
      Strip,
      strip_deep,
   };

   fn payload() -> serde_json::Value {
      json!({
         "user": { "id": "1", "effect": "mine" },
         "users": [
            { "id": "1", "effect": "mine" },
            { "id": "2", "effect": { "sku": 5 }, "name": "two" },
            { "id": "3", "effect": null },
         ],
      })
   }

   #[test]
   fn clearing_empties_the_field_and_keeps_your_own() {
      let mut json = payload();
      assert!(strip_deep(&mut json, &["effect".to_owned()], Some(1), None, Strip::Clear));
      assert_eq!(json["user"]["effect"], "mine");
      assert_eq!(json["users"][0]["effect"], "mine");
      assert_eq!(json["users"][1], json!({ "id": "2", "effect": null, "name": "two" }));
      assert!(!strip_deep(&mut json, &["effect".to_owned()], Some(1), None, Strip::Clear));
   }

   #[test]
   fn removing_drops_the_field() {
      let mut json = payload();
      assert!(strip_deep(&mut json, &["effect".to_owned()], None, None, Strip::Remove));
      assert_eq!(json["users"][1], json!({ "id": "2", "name": "two" }));
      assert_eq!(json["user"], json!({ "id": "1" }));
   }
}
