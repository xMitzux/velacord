use serde_json::{
   Map,
   Value as Json,
};

use super::snowflake;
use crate::wasm::bindings::velacord::api::data::Sweep;

pub(super) struct Sweeping<'a> {
   pub(super) names:   &'a [String],
   pub(super) sparing: Option<u64>,
   pub(super) how:     Sweep,
}

fn who_owns(fields: &Map<String, Json>) -> Option<u64> {
   let person = fields.get("user").and_then(|user| user.get("id"));
   person.or_else(|| fields.get("id")).and_then(snowflake)
}

impl Sweeping<'_> {
   pub(super) fn go(&self, json: &mut Json, above: Option<u64>) -> bool {
      let mut touched = false;
      if let Json::Array(items) = json {
         for item in items {
            touched |= self.go(item, above);
         }
      } else if let Json::Object(fields) = json {
         let owner = who_owns(fields).or(above);
         if self.sparing.is_none() || self.sparing != owner {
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
         Sweep::Remove => fields.remove(name).is_some(),
         Sweep::Empty => {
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

   fn sweep(json: &mut Json, how: Sweep, sparing: Option<u64>) -> bool {
      let names = ["effect".to_owned()];
      Sweeping {
         names: &names,
         sparing,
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
      assert!(sweep(&mut json, Sweep::Empty, Some(7)));
      assert_eq!(
         json[0],
         json!({ "user": { "id": "7", "effect": 1 }, "effect": 2 })
      );
      assert_eq!(
         json[1],
         json!({ "id": 8, "effect": null, "inner": { "effect": null } })
      );
      assert!(
         !sweep(&mut json, Sweep::Empty, Some(7)),
         "nothing is left to empty"
      );
   }

   #[test]
   fn removing_takes_the_field_away_everywhere() {
      let mut json = json!({ "effect": null, "list": [[{ "effect": 1, "name": "a" }]] });
      assert!(sweep(&mut json, Sweep::Remove, None));
      assert_eq!(json, json!({ "list": [[{ "name": "a" }]] }));
      assert!(!sweep(&mut json, Sweep::Remove, None));
   }
}
