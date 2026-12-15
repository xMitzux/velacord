use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use crate::velacord::plugin::{
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
};

pub const GROUP_DM: i64 = 3;
pub const FRIEND: i64 = 1;

thread_local! {
   static USERS: RefCell<HashMap<u64, String>> = RefCell::default();
   static SERVERS: RefCell<HashMap<u64, String>> = RefCell::default();
}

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

pub fn id(json: &Value, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

pub fn truthy(json: &Value, key: &str) -> bool {
   json.get(key).and_then(|value| value.boolean()).unwrap_or(false)
}

pub fn plural(count: u64, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

pub fn id_list(text: &str) -> HashSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}
