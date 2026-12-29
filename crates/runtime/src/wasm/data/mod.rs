mod doc;
mod messages;
mod path;
mod pull;
mod shape;
mod sweep;
mod way;

use std::sync::Arc;

pub use doc::Entity;
pub(crate) use doc::{
   Document,
   Lease,
};
use serde_json::Value as Json;
use shape::Form;
pub(crate) use shape::Shapes;
use sweep::Sweeping;
use wasmtime::component::Resource;

use crate::wasm::{
   Guest,
   bindings::velacord::api::data::{
      Host,
      HostTree,
      Kind,
      Packed,
      Sweep,
   },
   trouble::Trouble,
};

const SHOWN_OF_A_SHAPE: usize = 120;

pub(crate) fn snowflake(json: &Json) -> Option<u64> {
   json.as_u64().or_else(|| json.as_str()?.parse().ok())
}

fn whole(json: &Json) -> Option<i64> {
   json.as_i64().or_else(|| json.as_str()?.parse().ok())
}

const fn kind_of(json: &Json) -> Kind {
   match json {
      Json::Object(_) => Kind::Object,
      Json::Array(_) => Kind::List,
      Json::String(_) => Kind::Text,
      Json::Number(_) => Kind::Number,
      Json::Bool(_) => Kind::Truth,
      Json::Null => Kind::Nothing,
   }
}

impl Guest {
   fn entity(&self, tree: &Resource<Entity>) -> Option<&Entity> {
      self.table.get(tree).ok()
   }

   fn look<R>(
      &self,
      tree: &Resource<Entity>,
      path: &str,
      read: impl FnOnce(&Json) -> Option<R>,
   ) -> Option<R> {
      self.entity(tree)?.read_at(path, read)
   }

   fn hand_out(&mut self, trees: Vec<Entity>) -> Vec<Resource<Entity>> {
      let trees = trees.into_iter();
      trees
         .filter_map(|tree| self.table.push(tree).ok())
         .collect()
   }

   fn form(&mut self, shape: &str) -> Option<Arc<Form>> {
      let name = &self.plugin.name;
      self.shapes.form(shape, || {
         let start = shape.chars().take(SHOWN_OF_A_SHAPE).collect::<String>();
         log::warn!("[{name}] a shape that cannot be read: {start:?}");
      })
   }

   fn pack(&mut self, tree: &Entity, form: &Form) -> Option<Packed> {
      let (bytes, trees) = tree.pull(form)?;
      let trees = trees.into_iter().map(|tree| self.table.push(tree));
      Some(Packed {
         trees: trees.collect::<Result<_, _>>().ok()?,
         bytes,
      })
   }

   pub(crate) fn pull_from(&mut self, json: Json, shape: &str) -> Option<Packed> {
      let form = self.form(shape)?;
      self.pack(&Entity::owned(json), &form)
   }
}

impl Host for Guest {
   fn pull(&mut self, json: String, shape: String) -> Option<Packed> {
      self.pull_from(serde_json::from_str(&json).ok()?, &shape)
   }
}

impl HostTree for Guest {
   fn parse(&mut self, json: String) -> Option<Resource<Entity>> {
      let json = serde_json::from_str(&json).ok()?;
      self.table.push(Entity::owned(json)).ok()
   }

   fn kind(&mut self, tree: Resource<Entity>, path: String) -> Option<Kind> {
      self.look(&tree, &path, |json| Some(kind_of(json)))
   }

   fn at(&mut self, tree: Resource<Entity>, path: String) -> Option<Resource<Entity>> {
      let found = self.entity(&tree)?.at(&path)?;
      self.table.push(found).ok()
   }

   fn field(&mut self, tree: Resource<Entity>, name: String) -> Option<Resource<Entity>> {
      let found = self.entity(&tree)?.field(&name)?;
      self.table.push(found).ok()
   }

   fn list(&mut self, tree: Resource<Entity>, path: String) -> Vec<Resource<Entity>> {
      let found = self.entity(&tree).map(|tree| tree.list(&path));
      self.hand_out(found.unwrap_or_default())
   }

   fn fields(&mut self, tree: Resource<Entity>, path: String) -> Vec<(String, Resource<Entity>)> {
      let found = self.entity(&tree).map(|tree| tree.fields(&path));
      let found = found.into_iter().flatten();
      found
         .filter_map(|(name, field)| Some((name, self.table.push(field).ok()?)))
         .collect()
   }

   fn text(&mut self, tree: Resource<Entity>, path: String) -> Option<String> {
      self.look(&tree, &path, |json| json.as_str().map(str::to_owned))
   }

   fn id(&mut self, tree: Resource<Entity>, path: String) -> Option<u64> {
      self.look(&tree, &path, snowflake)
   }

   fn ids(&mut self, tree: Resource<Entity>, path: String) -> Vec<u64> {
      let ids = self.entity(&tree).map(|tree| tree.ids(&path));
      ids.unwrap_or_default()
   }

   fn whole(&mut self, tree: Resource<Entity>, path: String) -> Option<i64> {
      self.look(&tree, &path, whole)
   }

   fn number(&mut self, tree: Resource<Entity>, path: String) -> Option<f64> {
      self.look(&tree, &path, Json::as_f64)
   }

   fn truth(&mut self, tree: Resource<Entity>, path: String) -> Option<bool> {
      self.look(&tree, &path, Json::as_bool)
   }

   fn pull(&mut self, tree: Resource<Entity>, shape: String) -> Option<Packed> {
      let form = self.form(&shape)?;
      let tree = self.entity(&tree)?.clone();
      self.pack(&tree, &form)
   }

   fn messages(&mut self, tree: Resource<Entity>) -> Vec<Resource<Entity>> {
      let messages = self.entity(&tree).map(Entity::messages);
      self.hand_out(messages.unwrap_or_default())
   }

   fn json(&mut self, tree: Resource<Entity>, pretty: bool) -> String {
      let text = self.entity(&tree).and_then(|tree| {
         if pretty {
            tree.read(|json| serde_json::to_string_pretty(json).ok())
         } else {
            tree.text()
         }
      });
      text.unwrap_or_default()
   }

   fn copy(&mut self, tree: Resource<Entity>) -> Option<Resource<Entity>> {
      let copy = self.entity(&tree)?.copy()?;
      self.table.push(copy).ok()
   }

   fn put(&mut self, tree: Resource<Entity>, path: String, json: String) -> Result<(), Trouble> {
      let value = serde_json::from_str(&json).map_err(|_| Trouble::Invalid)?;
      let tree = self.entity(&tree).ok_or(Trouble::TooLate)?;
      tree.put(&path, value)
   }

   fn put_text(
      &mut self,
      tree: Resource<Entity>,
      path: String,
      text: String,
   ) -> Result<(), Trouble> {
      let tree = self.entity(&tree).ok_or(Trouble::TooLate)?;
      tree.put(&path, Json::String(text))
   }

   fn cut(&mut self, tree: Resource<Entity>, path: String) -> Result<bool, Trouble> {
      self.entity(&tree).ok_or(Trouble::TooLate)?.cut(&path)
   }

   fn sweep(
      &mut self,
      tree: Resource<Entity>,
      names: Vec<String>,
      how: Sweep,
      sparing: Option<u64>,
   ) -> bool {
      let sweeping = Sweeping {
         names: &names,
         sparing,
         how,
      };
      let swept = self
         .entity(&tree)
         .map(|tree| tree.edit(|json| Ok(sweeping.go(json, None))));
      swept == Some(Ok(true))
   }

   fn drop(&mut self, tree: Resource<Entity>) -> wasmtime::Result<()> {
      self.table.delete(tree)?;
      Ok(())
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   #[test]
   fn whole_numbers_also_come_out_of_text() {
      assert_eq!(whole(&json!("-12")), Some(-12));
      assert_eq!(whole(&json!(5)), Some(5));
      assert_eq!(whole(&json!(1.5)), None);
      assert_eq!(whole(&json!("1.5")), None);
   }
}
