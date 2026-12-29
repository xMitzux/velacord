use std::sync::Arc;

use serde_json::{
   Map,
   Value as Json,
};

use super::{
   doc::Entity,
   snowflake,
   way::{
      Spot,
      Way,
   },
};
use crate::wasm::trouble::Trouble;

const EACH: &str = "*";
const NEXT: &str = "-";
const DEEPEST: usize = 127;

fn parts(path: &str) -> impl Iterator<Item = &str> {
   let parts = (!path.is_empty()).then(|| path.split('/'));
   parts.into_iter().flatten()
}

fn number(part: &str) -> Option<usize> {
   let digits = part.bytes().all(|byte| byte.is_ascii_digit());
   part.parse().ok().filter(|_| digits)
}

fn step<'json>(json: &'json Json, part: &str) -> Option<&'json Json> {
   match json {
      Json::Object(fields) => fields.get(part),
      Json::Array(items) => items.get(number(part)?),
      _ => None,
   }
}

fn find<'json>(json: &'json Json, path: &str) -> Option<&'json Json> {
   parts(path).try_fold(json, step)
}

fn below<'a>(json: &Json, part: &'a str, spot: &'a Spot<'a>) -> Spot<'a> {
   match number(part) {
      Some(at) if json.is_array() => spot.item(at),
      _ => spot.field(part),
   }
}

fn each(json: &Json, path: Option<&str>, spot: &Spot<'_>, visit: &mut dyn FnMut(&Json, &Spot<'_>)) {
   let Some(path) = path else {
      visit(json, spot);
      return;
   };
   let (part, rest) = match path.split_once('/') {
      Some((part, rest)) => (part, Some(rest)),
      None => (path, None),
   };
   if let Json::Array(items) = json
      && part == EACH
   {
      for (at, item) in items.iter().enumerate() {
         each(item, rest, &spot.item(at), visit);
      }
   } else if let Some(found) = step(json, part) {
      each(found, rest, &below(json, part, spot), visit);
   }
}

fn way_to(json: &Json, path: Option<&str>, spot: &Spot<'_>) -> Option<Option<Arc<Way>>> {
   let Some(path) = path else {
      return Some(spot.way());
   };
   let (part, rest) = match path.split_once('/') {
      Some((part, rest)) => (part, Some(rest)),
      None => (path, None),
   };
   way_to(step(json, part)?, rest, &below(json, part, spot))
}

fn open<'json>(json: &'json mut Json, part: &str) -> Option<&'json mut Json> {
   if json.is_null() {
      *json = if part == NEXT {
         Json::Array(Vec::new())
      } else {
         Json::Object(Map::new())
      };
   }
   match json {
      Json::Object(fields) => Some(fields.entry(part).or_insert(Json::Null)),
      Json::Array(items) => {
         if part == NEXT {
            items.push(Json::Null);
            return items.last_mut();
         }
         items.get_mut(number(part)?)
      },
      _ => None,
   }
}

fn step_mut<'json>(json: &'json mut Json, part: &str) -> Option<&'json mut Json> {
   match json {
      Json::Object(fields) => fields.get_mut(part),
      Json::Array(items) => items.get_mut(number(part)?),
      _ => None,
   }
}

fn remove(json: &mut Json, part: &str) -> bool {
   match json {
      Json::Object(fields) => fields.remove(part).is_some(),
      Json::Array(items) => {
         let at = number(part).filter(|&at| at < items.len());
         at.map(|at| items.remove(at)).is_some()
      },
      _ => false,
   }
}

fn whole_path(path: &str) -> Option<&str> {
   Some(path).filter(|path| !path.is_empty())
}

impl Entity {
   fn spot(&self) -> Spot<'static> {
      Spot::start(self.way().cloned())
   }

   pub(crate) fn read_at<R>(&self, path: &str, read: impl FnOnce(&Json) -> Option<R>) -> Option<R> {
      self.read(|json| read(find(json, path)?))
   }

   pub(crate) fn at(&self, path: &str) -> Option<Self> {
      let way = self.read(|json| way_to(json, whole_path(path), &self.spot()))?;
      Some(self.with(way))
   }

   pub(crate) fn field(&self, name: &str) -> Option<Self> {
      let way = self.read(|json| {
         json.as_object()?.get(name)?;
         Some(self.spot().field(name).way())
      })?;
      Some(self.with(way))
   }

   pub(super) fn list(&self, path: &str) -> Vec<Self> {
      let mut ways = Vec::new();
      self.visit(path, &mut |json, spot| {
         let items = json.as_array().map_or(0, Vec::len);
         ways.extend((0..items).map(|at| spot.item(at).way()));
      });
      ways.into_iter().map(|way| self.with(way)).collect()
   }

   pub(super) fn ids(&self, path: &str) -> Vec<u64> {
      let mut ids = Vec::new();
      self.visit(path, &mut |json, _| {
         let items = json.as_array().into_iter().flatten();
         ids.extend(items.filter_map(snowflake));
      });
      ids
   }

   fn visit(&self, path: &str, visit: &mut dyn FnMut(&Json, &Spot<'_>)) {
      self.read(|json| {
         each(json, whole_path(path), &self.spot(), visit);
         Some(())
      });
   }

   pub(super) fn fields(&self, path: &str) -> Vec<(String, Self)> {
      let found = self.at(path).and_then(|object| {
         object.read(|json| {
            let spot = object.spot();
            let fields = json.as_object()?.keys();
            let fields = fields.map(|name| (name.clone(), self.with(spot.field(name).way())));
            Some(fields.collect())
         })
      });
      found.unwrap_or_default()
   }

   pub(super) fn found(&self, find: impl FnOnce(&Json, &Spot<'_>) -> Ways) -> Vec<Self> {
      let ways = self.read(|json| Some(find(json, &self.spot())));
      let ways = ways.into_iter().flatten();
      ways.map(|way| self.with(way)).collect()
   }

   pub(crate) fn put(&self, path: &str, value: Json) -> Result<(), Trouble> {
      let above = self.way().map_or(0, |way| way.length());
      let fits = above + parts(path).count() <= DEEPEST;
      self
         .edit(|json| {
            let place = fits.then(|| parts(path).try_fold(json, open)).flatten();
            *place.ok_or(Trouble::Invalid)? = value;
            Ok(true)
         })
         .map(drop)
   }

   pub(crate) fn cut(&self, path: &str) -> Result<bool, Trouble> {
      self.edit(|json| {
         let (above, last) = path.rsplit_once('/').unwrap_or(("", path));
         if path.is_empty() {
            return Err(Trouble::Invalid);
         }
         let holder = parts(above).try_fold(json, step_mut);
         Ok(holder.is_some_and(|holder| remove(holder, last)))
      })
   }
}

pub(super) type Ways = Vec<Option<Arc<Way>>>;

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;
   use crate::wasm::data::{
      Document,
      Lease,
   };

   fn texts(entities: &[Entity]) -> Vec<String> {
      entities.iter().filter_map(Entity::text).collect()
   }

   fn after(json: Json, path: &str, value: Json) -> Result<Json, Trouble> {
      let tree = Entity::owned(json);
      tree.put(path, value)?;
      Ok(tree.read(|json| Some(json.clone())).unwrap())
   }

   #[test]
   fn a_path_goes_through_fields_and_numbers() {
      let tree = Entity::owned(json!({
         "a": [{ "b": { "7": "seven" } }, null],
         "x/y": 1,
         "none": null,
      }));
      let text = |path: &str| tree.at(path).and_then(|found| found.text());
      assert_eq!(text("a/0/b/7").as_deref(), Some("\"seven\""));
      assert_eq!(text("a/1").as_deref(), Some("null"));
      assert_eq!(text("none").as_deref(), Some("null"));
      assert_eq!(text("").as_deref(), tree.text().as_deref());
      for gone in [
         "a/2",
         "a/-1",
         "a/+0",
         "a/-",
         "a/*",
         "a/0/b/7/x",
         "none/x",
         "x/y",
         "/",
      ] {
         assert!(tree.at(gone).is_none(), "{gone}");
      }
      assert_eq!(tree.field("x/y").unwrap().text().as_deref(), Some("1"));
      let inner = tree.at("a/0").unwrap();
      assert_eq!(
         inner.at("b/7").unwrap().text().as_deref(),
         Some("\"seven\""),
         "a path starts at its own handle"
      );
   }

   #[test]
   fn a_star_joins_every_list_and_skips_what_does_not_fit() {
      let ready = Entity::owned(json!({
         "guilds": [{ "channels": [{ "id": 1 }, 2] }, {}, 5, { "channels": [{ "id": 3 }] }],
         "private_channels": [{ "id": 4 }],
         "roles": ["7", 8, "x", null, -1],
         "groups": [["1", 2], "no list", [3]],
      }));
      assert_eq!(texts(&ready.list("guilds/*/channels")), [
         r#"{"id":1}"#,
         "2",
         r#"{"id":3}"#
      ]);
      assert_eq!(texts(&ready.list("private_channels")), [r#"{"id":4}"#]);
      assert_eq!(ready.ids("roles"), [7, 8]);
      assert_eq!(ready.ids("groups/*"), [1, 2, 3]);
      assert!(ready.list("guilds/0").is_empty() && ready.list("gone").is_empty());
      assert!(ready.ids("private_channels").is_empty());
      let list = ready.at("groups/0").unwrap();
      assert_eq!(list.ids(""), [1, 2]);
   }

   #[test]
   fn the_channels_of_an_event_come_from_one_path() {
      let ids = |json: Json, path: &str| {
         let channels = Entity::owned(json).list(path);
         let ids = channels
            .iter()
            .map(|channel| channel.read_at("id", snowflake));
         ids.map(Option::unwrap_or_default).collect::<Vec<_>>()
      };
      let ready =
         json!({ "guilds": [{ "channels": [{ "id": 1 }] }, {}, { "channels": [{ "id": 3 }] }] });
      assert_eq!(ids(ready, "guilds/*/channels"), [1, 3]);
      assert_eq!(ids(json!({ "channels": [{ "id": 5 }] }), "channels"), [5]);
   }

   #[test]
   fn fields_come_with_their_names() {
      let tree = Entity::owned(json!({ "user": { "a/b": 1, "c": null }, "list": [1] }));
      let fields = tree.fields("user");
      let shown = fields
         .iter()
         .map(|(name, field)| (name.as_str(), field.text().unwrap()));
      assert_eq!(shown.collect::<Vec<_>>(), [
         ("a/b", "1".to_owned()),
         ("c", "null".to_owned())
      ]);
      assert!(tree.fields("list").is_empty() && tree.fields("gone").is_empty());
   }

   #[test]
   fn a_value_makes_its_own_way() {
      let put = |json: Json, path: &str| after(json, path, json!(9));
      assert_eq!(
         put(json!({}), "a/b/c"),
         Ok(json!({ "a": { "b": { "c": 9 } } }))
      );
      assert_eq!(
         put(json!({ "a": null }), "a/b"),
         Ok(json!({ "a": { "b": 9 } }))
      );
      assert_eq!(put(json!(null), "a"), Ok(json!({ "a": 9 })));
      assert_eq!(put(json!({ "a": 1 }), "a"), Ok(json!({ "a": 9 })));
      assert_eq!(put(json!({ "a": 1 }), ""), Ok(json!(9)));
      assert_eq!(put(json!([1, 2]), "1"), Ok(json!([1, 9])));
      assert_eq!(put(json!([1, 2]), "-"), Ok(json!([1, 2, 9])));
      assert_eq!(put(json!([1]), "-/a"), Ok(json!([1, { "a": 9 }])));
      assert_eq!(put(json!({ "l": [] }), "l/-"), Ok(json!({ "l": [9] })));
   }

   #[test]
   fn a_way_that_does_not_fit_changes_nothing() {
      let doc = Document::new(json!({ "a": 1, "l": [1] }));
      let tree = Lease::writing(&doc).root();
      for path in ["a/b", "l/1", "l/x", "l/0/x", "a/b/c"] {
         assert_eq!(tree.put(path, json!(9)), Err(Trouble::Invalid), "{path}");
      }
      assert_eq!(tree.text().as_deref(), Some(r#"{"a":1,"l":[1]}"#));
      assert!(!doc.edited());
   }

   #[test]
   fn a_way_does_not_get_deeper_than_can_be_read_again() {
      let path = |parts: usize| vec!["a"; parts].join("/");
      let tree = Entity::owned(json!({}));
      assert_eq!(tree.put(&path(127), json!(1)), Ok(()));
      assert_eq!(tree.put(&path(128), json!(1)), Err(Trouble::Invalid));
      let deep = tree.at(&path(100)).unwrap();
      assert_eq!(deep.put(&path(28), json!(1)), Err(Trouble::Invalid));
   }

   #[test]
   fn the_next_place_of_nothing_starts_a_list() {
      let doc = Document::new(json!({ "gone": null }));
      let tree = Lease::writing(&doc).root();
      tree.put("gone/-", json!(1)).unwrap();
      tree.put("gone/-", json!(2)).unwrap();
      tree.put("new/-/name", json!("x")).unwrap();
      assert_eq!(
         doc.read(Json::clone),
         json!({ "gone": [1, 2], "new": [{ "name": "x" }] })
      );
   }

   #[test]
   fn cutting_says_whether_there_was_something() {
      let doc = Document::new(json!({ "a": { "b": 1, "c": null }, "l": [1, 2, 3] }));
      let tree = Lease::writing(&doc).root();
      for gone in ["x", "a/x", "x/y", "l/3", "l/-", "a/b/c"] {
         assert_eq!(tree.cut(gone), Ok(false), "{gone}");
      }
      assert_eq!(tree.cut(""), Err(Trouble::Invalid));
      assert!(!doc.edited());
      assert_eq!(tree.cut("a/b"), Ok(true));
      assert_eq!(tree.cut("a/c"), Ok(true));
      assert_eq!(tree.cut("l/1"), Ok(true));
      assert_eq!(tree.text().as_deref(), Some(r#"{"a":{},"l":[1,3]}"#));
      assert!(doc.edited());
   }

   #[test]
   fn a_tree_that_is_only_shown_or_came_back_late_stays_as_it_is() {
      let doc = Document::new(json!({ "a": 1 }));
      let shown = Lease::reading(&doc).root();
      assert_eq!(shown.put("a", json!(2)), Err(Trouble::NotAllowed));
      assert_eq!(shown.cut("a"), Err(Trouble::NotAllowed));
      let lease = Lease::writing(&doc);
      let late = lease.root();
      lease.end();
      assert_eq!(late.put("a", json!(2)), Err(Trouble::TooLate));
      assert_eq!(late.cut("a"), Err(Trouble::TooLate));
      assert_eq!(late.text().as_deref(), Some(r#"{"a":1}"#));
   }

   #[test]
   fn a_handle_whose_data_is_gone_reads_nothing_and_writes_nothing() {
      let tree = Entity::owned(json!({ "a": { "b": 1 } }));
      let inner = tree.at("a/b").unwrap();
      assert_eq!(tree.cut("a"), Ok(true));
      assert!(inner.text().is_none() && inner.at("").is_none());
      assert_eq!(inner.put("", json!(2)), Err(Trouble::TooLate));
   }
}
