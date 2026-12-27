use serde_json::{
   Map,
   Value as Json,
};
use wasmtime::component::Resource;

use crate::wasm::{
   Guest,
   bindings::velacord::plugin::json::{
      Host,
      HostValue,
      Kind,
   },
   entities::{
      Entity,
      Hop,
      snowflake,
      text,
   },
};

const fn kind_of(json: &Json) -> Kind {
   match json {
      Json::Object(_) => Kind::Object,
      Json::Array(_) => Kind::Array,
      Json::String(_) => Kind::Text,
      Json::Number(_) => Kind::Number,
      Json::Bool(_) => Kind::Boolean,
      Json::Null => Kind::Null,
   }
}

fn whole(json: &Json) -> Option<i64> {
   json.as_i64().or_else(|| json.as_str()?.parse().ok())
}

impl Guest {
   fn ask<R>(&self, value: &Resource<Entity>, read: impl FnOnce(&Json) -> Option<R>) -> Option<R> {
      self.table.get(value).ok()?.read(read)
   }

   fn alter<R>(
      &self,
      value: &Resource<Entity>,
      alter: impl FnOnce(&mut Json) -> Option<R>,
   ) -> bool {
      self
         .table
         .get(value)
         .is_ok_and(|value| value.edit(alter).is_ok())
   }

   fn strip(
      &self,
      value: &Resource<Entity>,
      names: &[String],
      spare: Option<u64>,
      how: How,
   ) -> bool {
      let stripping = Stripping { names, spare, how };
      self.alter(value, |json| stripping.go(json, None).then_some(()))
   }
}

impl Host for Guest {}

impl HostValue for Guest {
   fn parse(&mut self, text: String) -> Option<Resource<Entity>> {
      let json = serde_json::from_str(&text).ok()?;
      self.table.push(Entity::owned(json)).ok()
   }

   fn kind(&mut self, value: Resource<Entity>) -> Kind {
      self
         .ask(&value, |json| Some(kind_of(json)))
         .unwrap_or(Kind::Null)
   }

   fn get(&mut self, value: Resource<Entity>, key: String) -> Option<Resource<Entity>> {
      let field = self.table.get(&value).ok()?.field(key)?;
      self.table.push(field).ok()
   }

   fn fields(
      &mut self,
      value: Resource<Entity>,
      keys: Vec<String>,
   ) -> Vec<Option<Resource<Entity>>> {
      let parent = self.table.get(&value).ok().cloned();
      let mut found = Vec::with_capacity(keys.len());
      for key in keys {
         let field = parent.as_ref().and_then(|parent| parent.field(key));
         found.push(field.and_then(|field| self.table.push(field).ok()));
      }
      found
   }

   fn items(&mut self, value: Resource<Entity>) -> Vec<Resource<Entity>> {
      let Ok(list) = self.table.get(&value).cloned() else {
         return Vec::new();
      };
      let count = list.read(|json| Some(json.as_array()?.len())).unwrap_or(0);
      self.hand_out((0..count).map(|at| list.below([Hop::Item(at)])))
   }

   fn entries(&mut self, value: Resource<Entity>) -> Vec<(String, Resource<Entity>)> {
      let Ok(object) = self.table.get(&value).cloned() else {
         return Vec::new();
      };
      let names = object.read(|json| Some(json.as_object()?.keys().cloned().collect::<Vec<_>>()));
      let mut found = Vec::new();
      for name in names.unwrap_or_default() {
         let field = object.below([Hop::Field(name.clone().into())]);
         if let Ok(field) = self.table.push(field) {
            found.push((name, field));
         }
      }
      found
   }

   fn boolean(&mut self, value: Resource<Entity>) -> Option<bool> {
      self.ask(&value, Json::as_bool)
   }

   fn number(&mut self, value: Resource<Entity>) -> Option<f64> {
      self.ask(&value, Json::as_f64)
   }

   fn integer(&mut self, value: Resource<Entity>) -> Option<i64> {
      self.ask(&value, whole)
   }

   fn unsigned(&mut self, value: Resource<Entity>) -> Option<u64> {
      self.ask(&value, snowflake)
   }

   fn text(&mut self, value: Resource<Entity>) -> Option<String> {
      self.ask(&value, text)
   }

   fn to_text(&mut self, value: Resource<Entity>) -> String {
      self
         .table
         .get(&value)
         .ok()
         .and_then(Entity::text)
         .unwrap_or_default()
   }

   fn to_pretty_text(&mut self, value: Resource<Entity>) -> String {
      self
         .ask(&value, |json| serde_json::to_string_pretty(json).ok())
         .unwrap_or_default()
   }

   fn set(&mut self, value: Resource<Entity>, key: String, json: String) -> bool {
      serde_json::from_str::<Json>(&json).is_ok_and(|new| {
         self.alter(&value, |json| {
            json.as_object_mut()?.insert(key, new);
            Some(())
         })
      })
   }

   fn remove(&mut self, value: Resource<Entity>, key: String) -> bool {
      self.alter(&value, |json| json.as_object_mut()?.remove(&key))
   }

   fn remove_deep(
      &mut self,
      value: Resource<Entity>,
      keys: Vec<String>,
      keep: Option<u64>,
   ) -> bool {
      self.strip(&value, &keys, keep, How::Remove)
   }

   fn clear_deep(&mut self, value: Resource<Entity>, keys: Vec<String>, keep: Option<u64>) -> bool {
      self.strip(&value, &keys, keep, How::Empty)
   }

   fn drop(&mut self, value: Resource<Entity>) -> wasmtime::Result<()> {
      self.table.delete(value)?;
      Ok(())
   }
}

#[derive(Clone, Copy)]
enum How {
   Remove,
   Empty,
}

struct Stripping<'a> {
   names: &'a [String],
   spare: Option<u64>,
   how:   How,
}

fn owner_of(fields: &Map<String, Json>) -> Option<u64> {
   let person = fields.get("user").and_then(|user| user.get("id"));
   person.or_else(|| fields.get("id")).and_then(snowflake)
}

impl Stripping<'_> {
   fn go(&self, json: &mut Json, above: Option<u64>) -> bool {
      let mut touched = false;
      if let Json::Array(items) = json {
         for item in items {
            touched |= self.go(item, above);
         }
      } else if let Json::Object(fields) = json {
         let owner = owner_of(fields).or(above);
         if self.spare.is_none() || self.spare != owner {
            for name in self.names {
               touched |= self.strip(fields, name);
            }
         }
         for (_, field) in fields {
            touched |= self.go(field, owner);
         }
      }
      touched
   }

   fn strip(&self, fields: &mut Map<String, Json>, name: &str) -> bool {
      match self.how {
         How::Remove => fields.remove(name).is_some(),
         How::Empty => {
            fields
               .get_mut(name)
               .is_some_and(|field| !field.take().is_null())
         },
      }
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   fn strip(json: &mut Json, how: How, spare: Option<u64>) -> bool {
      let names = ["effect".to_owned()];
      Stripping {
         names: &names,
         spare,
         how,
      }
      .go(json, None)
   }

   #[test]
   fn emptying_keeps_the_field_and_spares_your_own() {
      let mut json = json!([
         { "user": { "id": "7", "effect": 1 }, "effect": 2 },
         { "id": 8, "effect": { "sku": 5 }, "inner": { "effect": true } },
         { "id": "9", "effect": null },
      ]);
      assert!(strip(&mut json, How::Empty, Some(7)));
      assert_eq!(
         json[0],
         json!({ "user": { "id": "7", "effect": 1 }, "effect": 2 })
      );
      assert_eq!(
         json[1],
         json!({ "id": 8, "effect": null, "inner": { "effect": null } })
      );
      assert!(
         !strip(&mut json, How::Empty, Some(7)),
         "nothing is left to empty"
      );
   }

   #[test]
   fn removing_takes_the_field_away_everywhere() {
      let mut json = json!({ "effect": null, "list": [[{ "effect": 1, "name": "a" }]] });
      assert!(strip(&mut json, How::Remove, None));
      assert_eq!(json, json!({ "list": [[{ "name": "a" }]] }));
      assert!(!strip(&mut json, How::Remove, None));
   }

   #[test]
   fn whole_numbers_also_come_out_of_text() {
      assert_eq!(whole(&json!("-12")), Some(-12));
      assert_eq!(whole(&json!(5)), Some(5));
      assert_eq!(whole(&json!(1.5)), None);
      assert_eq!(whole(&json!("1.5")), None);
   }
}
