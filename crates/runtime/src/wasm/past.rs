use wasmtime::component::{
   Accessor,
   HasSelf,
   Resource,
};

use super::{
   Guest,
   bindings::velacord::api::past::{
      Cell,
      Host,
      HostWithStore,
      Table,
   },
   calls::owner,
   data::Entity,
   session::aside,
};
use crate::store;

impl From<store::Cell> for Cell {
   fn from(cell: store::Cell) -> Self {
      match cell {
         store::Cell::Blob(bytes) => Self::Bytes(bytes),
         store::Cell::Text(text) => Self::Text(text),
         store::Cell::Float(number) => Self::Number(number),
         store::Cell::Integer(number) => Self::Whole(number),
         store::Cell::Null => Self::Nothing,
      }
   }
}

impl Host for Guest {}

impl<T: Send> HostWithStore<T> for HasSelf<Guest> {
   async fn ask(
      accessor: &Accessor<T, Self>,
      sql: String,
      values: Vec<String>,
   ) -> Result<Table, String> {
      let files = crate::state()
         .ok_or("the runtime has not started")?
         .files_dir();
      let plugin = owner(accessor);
      let answer = aside(&plugin, move || {
         let database = store::database(&files)?;
         store::query(&database, &sql, &values)
      });
      let found = answer
         .await
         .ok_or("no thread")?
         .map_err(|err| err.to_string())?;
      let rows = found
         .rows
         .into_iter()
         .map(|row| row.into_iter().map(Cell::from).collect());
      Ok(Table {
         rows:    rows.collect(),
         columns: found.columns,
      })
   }

   async fn message(accessor: &Accessor<T, Self>, id: u64) -> Option<Resource<Entity>> {
      let drawn = crate::platform().and_then(|platform| platform.drawn_message(id));
      let message = match drawn.and_then(|text| serde_json::from_str(&text).ok()) {
         Some(message) => message,
         None => {
            let files = crate::state()?.files_dir();
            aside(&owner(accessor), move || store::message(&files, id)).await??
         },
      };
      accessor.with(|mut access| access.get().table.push(Entity::owned(message)).ok())
   }
}
