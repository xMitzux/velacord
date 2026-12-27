use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::plugin::ui::{
      self,
      HostCompletions,
      UiError,
   },
   next_id,
   ui::{
      platform,
      refusal,
   },
};
use crate::{
   Completion,
   WasmCompletions,
};

const MOST_ROWS: usize = 1024;
const LONGEST_NAME: usize = 256;
const LONGEST_INSERT: usize = 2048;

pub struct Completions(u64);

impl Drop for Completions {
   fn drop(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.completions_removed(self.0);
      }
   }
}

fn checked(rows: Vec<ui::Completion>) -> Result<Vec<Completion>, UiError> {
   if !(1..=MOST_ROWS).contains(&rows.len()) {
      return Err(UiError::Refused);
   }
   let rows = rows.into_iter().map(|ui::Completion { name, insert }| {
      let fits = (1..=LONGEST_NAME).contains(&name.len()) && insert.len() <= LONGEST_INSERT;
      fits
         .then_some(Completion { name, insert })
         .ok_or(UiError::Refused)
   });
   rows.collect()
}

impl Guest {
   pub(super) fn complete(
      &mut self,
      rows: Vec<ui::Completion>,
   ) -> Result<Resource<Completions>, UiError> {
      let platform = platform()?;
      let offered = WasmCompletions {
         id:     next_id(),
         plugin: self.plugin.name.clone(),
         rows:   checked(rows)?,
      };
      let id = offered.id;
      platform.completions_added(offered).map_err(refusal)?;
      self
         .table
         .push(Completions(id))
         .map_err(|_| UiError::Failed)
   }
}

impl HostCompletions for Guest {
   fn drop(&mut self, completions: Resource<Completions>) -> wasmtime::Result<()> {
      self.table.delete(completions)?;
      Ok(())
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn row(name: usize, insert: usize) -> ui::Completion {
      ui::Completion {
         name:   "n".repeat(name),
         insert: "i".repeat(insert),
      }
   }

   #[test]
   fn a_list_needs_rows_of_a_sensible_size() {
      assert_eq!(checked(vec![row(1, 0), row(256, 2048)]).unwrap().len(), 2);
      assert!(checked(vec![row(1, 1); 1024]).is_ok());
      let refused = [
         Vec::new(),
         vec![row(1, 1); 1025],
         vec![row(1, 1), row(0, 1)],
         vec![row(257, 1)],
         vec![row(1, 2049)],
      ];
      for rows in refused {
         assert!(checked(rows).is_err());
      }
   }
}
