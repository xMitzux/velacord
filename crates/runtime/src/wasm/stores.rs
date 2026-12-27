use wasmtime::component::{
   Accessor,
   HasSelf,
   Resource,
};

use super::{
   Guest,
   bindings::velacord::plugin::stores::{
      self,
      Cell,
      Rows,
   },
   calls::owner,
   entities::Entity,
   session::off_thread,
};
use crate::store;

impl From<store::Cell> for Cell {
   fn from(cell: store::Cell) -> Self {
      match cell {
         store::Cell::Blob(bytes) => Self::Blob(bytes),
         store::Cell::Text(text) => Self::Text(text),
         store::Cell::Float(number) => Self::Real(number),
         store::Cell::Integer(number) => Self::Integer(number),
         store::Cell::Null => Self::Null,
      }
   }
}

impl stores::Host for Guest {}

impl<T: Send> stores::HostWithStore<T> for HasSelf<Guest> {
   async fn sql(
      accessor: &Accessor<T, Self>,
      query: String,
      args: Vec<String>,
   ) -> Result<Rows, String> {
      let files = crate::state()
         .ok_or("the runtime has not started")?
         .files_dir();
      let plugin = owner(accessor);
      let answer = off_thread(&plugin, move || {
         let database = store::database(&files)?;
         store::query(&database, &query, &args)
      });
      let found = answer
         .await
         .ok_or("no thread")?
         .map_err(|err| err.to_string())?;
      let rows = found
         .rows
         .into_iter()
         .map(|row| row.into_iter().map(Cell::from).collect());
      Ok(Rows {
         rows:    rows.collect(),
         columns: found.columns,
      })
   }

   async fn find_message(accessor: &Accessor<T, Self>, id: u64) -> Option<Resource<Entity>> {
      let drawn = crate::platform().and_then(|platform| platform.drawn_message(id));
      let message = match drawn.and_then(|text| serde_json::from_str(&text).ok()) {
         Some(message) => message,
         None => {
            let files = crate::state()?.files_dir();
            off_thread(&owner(accessor), move || store::message(&files, id)).await??
         },
      };
      accessor.with(|mut access| access.get().table.push(Entity::seen(message)).ok())
   }
}
