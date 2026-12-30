use super::{
   Guest,
   bindings::velacord::api::chat,
   next_id,
   trouble::{
      Trouble,
      platform,
   },
};
use crate::{
   Completion,
   WasmHints,
};

const MOST_ROWS: usize = 1024;
const LETTERS_PER_NAME: usize = 256;
const LONGEST_INSERT: usize = 2048;

fn checked(rows: Vec<chat::Completion>) -> Result<Vec<Completion>, Trouble> {
   if !(1..=MOST_ROWS).contains(&rows.len()) {
      return Err(Trouble::NotAllowed);
   }
   let rows = rows.into_iter().map(|chat::Completion { name, writes }| {
      let fits = (1..=LETTERS_PER_NAME).contains(&name.len()) && writes.len() <= LONGEST_INSERT;
      fits
         .then_some(Completion {
            name,
            insert: writes,
         })
         .ok_or(Trouble::NotAllowed)
   });
   rows.collect()
}

impl Guest {
   pub(super) fn offer_completions(&self, rows: Vec<chat::Completion>) -> Result<u64, Trouble> {
      let platform = platform()?;
      let offered = WasmHints {
         id:     next_id(),
         plugin: self.plugin.name.clone(),
         rows:   checked(rows)?,
      };
      let id = offered.id;
      platform.hints_added(offered)?;
      Ok(id)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn row(name: usize, writes: usize) -> chat::Completion {
      chat::Completion {
         name:   "n".repeat(name),
         writes: "w".repeat(writes),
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
