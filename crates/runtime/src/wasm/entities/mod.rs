mod doc;
mod flags;
mod message;
mod parts;
mod shapes;

use std::sync::Arc;

pub use doc::Entity;
pub(crate) use doc::{
   Document,
   Hop,
   Lease,
};
pub(crate) use message::sticker_format;
use serde_json::{
   Map,
   Value as Json,
};
use wasmtime::component::Resource;

use crate::wasm::{
   Guest,
   bindings::velacord::plugin::entities::EditError,
};

pub struct Body {
   pub(crate) root:  Entity,
   pub(crate) bytes: Arc<Vec<u8>>,
   pub(crate) json:  bool,
}

pub(crate) fn snowflake(json: &Json) -> Option<u64> {
   json.as_u64().or_else(|| json.as_str()?.parse().ok())
}

pub(crate) fn text(json: &Json) -> Option<String> {
   json.as_str().map(str::to_owned)
}

impl Guest {
   pub(crate) fn hand_out(
      &mut self,
      entities: impl IntoIterator<Item = Entity>,
   ) -> Vec<Resource<Entity>> {
      entities
         .into_iter()
         .filter_map(|entity| self.table.push(entity).ok())
         .collect()
   }

   fn view(&self, entity: &Resource<Entity>) -> Option<&Entity> {
      self.table.get(entity).ok()
   }

   fn peek<R>(
      &self,
      entity: &Resource<Entity>,
      name: &str,
      read: impl FnOnce(&Json) -> Option<R>,
   ) -> Option<R> {
      self.view(entity)?.read(|json| read(json.get(name)?))
   }

   fn part(&mut self, entity: &Resource<Entity>, name: &'static str) -> Option<Resource<Entity>> {
      self.peek(entity, name, |json| json.is_object().then_some(()))?;
      let part = self.view(entity)?.below([Hop::field(name)]);
      self.table.push(part).ok()
   }

   fn parts(
      &mut self,
      entity: &Resource<Entity>,
      find: impl FnOnce(&Entity) -> Vec<Entity>,
   ) -> Vec<Resource<Entity>> {
      let found = self.view(entity).map(find);
      self.hand_out(found.into_iter().flatten())
   }

   fn change(
      &self,
      entity: &Resource<Entity>,
      change: impl FnOnce(&mut Map<String, Json>),
   ) -> Result<(), EditError> {
      let entity = self.view(entity).ok_or(EditError::TooLate)?;
      entity.edit(|json| json.as_object_mut().map(change))
   }

   fn put(
      &self,
      entity: &Resource<Entity>,
      name: &str,
      value: impl Into<Json>,
   ) -> Result<(), EditError> {
      self.change(entity, |fields| {
         fields.insert(name.to_owned(), value.into());
      })
   }
}
