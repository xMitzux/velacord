use std::collections::HashSet;

use velacord_sdk::{
   app::{
      self,
      Level,
   },
   past::{
      self,
      Cell,
   },
};

pub const FRIEND: i64 = 1;

pub fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      Cell::Number(number) => Some(number.to_string()),
      Cell::Nothing => None,
   }
   .filter(|text| !text.is_empty())
}

pub async fn rows(query: &str, args: Vec<String>) -> Vec<Vec<Cell>> {
   match past::ask(query.to_owned(), args).await {
      Ok(found) => found.rows,
      Err(err) => {
         app::log(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

pub async fn friends() -> Option<HashSet<u64>> {
   let found = past::ask(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM relationships".to_owned(),
      Vec::new(),
   )
   .await;
   let found = match found {
      Ok(found) => found,
      Err(err) => {
         app::note(&format!("reading friends: {err}"));
         return None;
      },
   };
   Some(
      found
         .rows
         .iter()
         .filter(|row| {
            cell_text(row.get(1)).and_then(|kind| kind.parse::<i64>().ok()) == Some(FRIEND)
         })
         .filter_map(|row| cell_text(row.first())?.parse::<u64>().ok())
         .collect(),
   )
}
