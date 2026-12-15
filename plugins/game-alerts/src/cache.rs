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

pub const FRIEND: i64 = 1;
const NAME_LIMIT: usize = 3000;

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

pub async fn rows(query: &str, args: Vec<String>) -> Vec<Vec<Cell>> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows,
      Err(err) => {
         write(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

pub async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   rows(query, args).await.into_iter().next().unwrap_or_default()
}

fn remember<T>(map: &mut HashMap<u64, T>, id: u64, value: T) {
   if map.len() >= NAME_LIMIT {
      map.clear();
   }
   map.insert(id, value);
}

pub fn learn_user(user: u64, name: &str) {
   if name.is_empty() {
      return;
   }
   USERS.with_borrow_mut(|users| remember(users, user, name.to_owned()));
}

pub fn name_in(user: &Value) -> Option<String> {
   ["global_name", "username"].into_iter().find_map(|key| {
      user.get(key)
         .and_then(|name| name.text())
         .map(|name| name.trim().to_owned())
         .filter(|name| !name.is_empty())
   })
}

pub fn known_user(user: u64) -> Option<String> {
   USERS.with_borrow(|users| users.get(&user).cloned())
}

pub async fn user_name(user: u64) -> String {
   if let Some(name) = known_user(user) {
      return name;
   }
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   match cell_text(row.first()).or_else(|| cell_text(row.get(1))) {
      Some(name) => {
         learn_user(user, &name);
         name
      },
      None => "Someone".to_owned(),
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

pub fn id(json: &Value, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

pub fn text(json: &Value, key: &str) -> Option<String> {
   json.get(key)?
      .text()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

pub fn id_list(text: &str) -> HashSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}
