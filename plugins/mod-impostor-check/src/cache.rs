use std::collections::HashSet;

use crate::velacord::plugin::{
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
};

pub const FRIEND: i64 = 1;

pub fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Real(number) => Some(number.to_string()),
      Cell::Null => None,
   }
   .filter(|text| !text.is_empty())
}

pub async fn rows(query: &str, args: Vec<String>) -> Vec<Vec<Cell>> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows,
      Err(err) => {
         write(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

pub async fn friends() -> Option<HashSet<u64>> {
   let found = sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM relationships".to_owned(),
      Vec::new(),
   )
   .await;
   let found = match found {
      Ok(found) => found,
      Err(err) => {
         write(Level::Info, &format!("reading friends: {err}"));
         return None;
      },
   };
   Some(
      found
         .rows
         .iter()
         .filter(|row| cell_text(row.get(1)).and_then(|kind| kind.parse::<i64>().ok()) == Some(FRIEND))
         .filter_map(|row| cell_text(row.first())?.parse::<u64>().ok())
         .collect(),
   )
}
