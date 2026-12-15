use std::{
   cell::RefCell,
   collections::{
      HashMap,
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

pub async fn server_name(guild: u64) -> Option<String> {
   if let Some(name) = SERVERS.with_borrow(|servers| servers.get(&guild).cloned()) {
      return Some(name);
   }
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name') FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await;
   let name = cell_text(row.first()).or_else(|| cell_text(row.get(1)))?;
   SERVERS.with_borrow_mut(|servers| remember(servers, guild, name.clone()));
   Some(name)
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

pub fn truthy(json: &Value, key: &str) -> bool {
   json.get(key).and_then(|value| value.boolean()).unwrap_or(false)
}
