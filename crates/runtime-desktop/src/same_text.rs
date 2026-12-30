use std::fmt;

use serde::{
   Deserialize,
   Deserializer,
   de::{
      MapAccess,
      Visitor,
   },
};
use serde_json::{
   Value as Json,
   value::RawValue,
};

struct Fields<'text>(Vec<(String, &'text RawValue)>);

impl<'de> Deserialize<'de> for Fields<'de> {
   fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
      struct InOrder;

      impl<'de> Visitor<'de> for InOrder {
         type Value = Fields<'de>;

         fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
            out.write_str("an object")
         }

         fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut fields = Vec::new();
            while let Some(field) = map.next_entry()? {
               fields.push(field);
            }
            Ok(Fields(fields))
         }
      }

      deserializer.deserialize_map(InOrder)
   }
}

#[must_use]
pub fn with_changes(original: &str, changed: &str) -> Option<String> {
   let before = serde_json::from_str::<Json>(original).ok()?;
   let after = serde_json::from_str::<Json>(changed).ok()?;
   let mut text = String::with_capacity(original.len().max(changed.len()));
   write(&mut text, original, &before, &after);
   Some(text)
}

fn write(out: &mut String, original: &str, before: &Json, after: &Json) {
   if before == after {
      out.push_str(original);
      return;
   }
   let start = out.len();
   let kept = match (before, after) {
      (Json::Object(before), Json::Object(after)) => {
         serde_json::from_str::<Fields<'_>>(original)
            .ok()
            .filter(|Fields(fields)| fields.len() == before.len())
            .map(|Fields(fields)| {
               let old = fields.iter().filter_map(|(key, text)| {
                  let (before, after) = before.get(key).zip(after.get(key))?;
                  Some((key, Some((text.get(), before)), after))
               });
               let new = after
                  .iter()
                  .filter(|(key, _)| !before.contains_key(*key))
                  .map(|(key, after)| (key, None, after));
               out.push('{');
               for (place, (key, was, after)) in old.chain(new).enumerate() {
                  if place > 0 {
                     out.push(',');
                  }
                  out.push_str(&Json::from(key.as_str()).to_string());
                  out.push(':');
                  match was {
                     Some((text, before)) => write(out, text, before, after),
                     None => out.push_str(&after.to_string()),
                  }
               }
               out.push('}');
            })
      },
      (Json::Array(before), Json::Array(after)) if before.len() == after.len() => {
         serde_json::from_str::<Vec<&RawValue>>(original)
            .ok()
            .map(|texts| {
               out.push('[');
               for (place, ((text, before), after)) in
                  texts.iter().zip(before).zip(after).enumerate()
               {
                  if place > 0 {
                     out.push(',');
                  }
                  write(out, text.get(), before, after);
               }
               out.push(']');
            })
      },
      _ => None,
   };
   if kept.is_none() {
      out.truncate(start);
      out.push_str(&after.to_string());
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn changed(original: &str, change: impl FnOnce(&mut Json)) -> String {
      let mut json = serde_json::from_str::<Json>(original).unwrap();
      change(&mut json);
      let text = with_changes(original, &json.to_string()).unwrap();
      assert_eq!(serde_json::from_str::<Json>(&text).unwrap(), json);
      text
   }

   #[test]
   fn everything_but_the_change_stays_letter_by_letter() {
      let original =
         r#"{"v":9,"user":{"name":"z\u00e4h","id":"1"},"guilds":[{"b": 1.50,"a":[ ]},{"c":1e2}]}"#;
      assert_eq!(changed(original, |_| ()), original);
      assert_eq!(
         changed(original, |json| json["user"]["id"] = "2".into()),
         original.replace(r#""id":"1""#, r#""id":"2""#)
      );
      assert_eq!(
         changed(original, |json| json["guilds"][1]["c"] = 7.into()),
         original.replace("1e2", "7")
      );
   }

   #[test]
   fn new_fields_go_to_the_end_and_removed_ones_are_gone() {
      let original = r#"{"z":1,"y":{"b":2,"a":3},"x":[1,2]}"#;
      assert_eq!(
         changed(original, |json| json["y"]["0"] = true.into()),
         r#"{"z":1,"y":{"b":2,"a":3,"0":true},"x":[1,2]}"#
      );
      assert_eq!(
         changed(original, |json| {
            json["y"].as_object_mut().unwrap().remove("b");
         }),
         r#"{"z":1,"y":{"a":3},"x":[1,2]}"#
      );
      assert_eq!(
         changed(original, |json| {
            json["x"] = serde_json::json!([1, 2, {"k": null}])
         }),
         r#"{"z":1,"y":{"b":2,"a":3},"x":[1,2,{"k":null}]}"#
      );
   }

   #[test]
   fn odd_objects_are_still_right() {
      let twice = r#"{"a":1,"a":2,"b":3}"#;
      assert_eq!(
         changed(twice, |json| json["b"] = 4.into()),
         r#"{"a":2,"b":4}"#
      );
      let quoted = r#"{"a\"b":{"c":1},"d":2}"#;
      assert_eq!(
         changed(quoted, |json| json["d"] = 3.into()),
         r#"{"a\"b":{"c":1},"d":3}"#
      );
      assert!(with_changes("{", "{}").is_none());
   }
}
