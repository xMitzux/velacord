#![allow(dead_code)]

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

pub fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Real(_) | Cell::Null => None,
   }
   .filter(|text| !text.is_empty())
}

pub async fn rows(plugin: &str, query: &str, args: Vec<String>) -> Vec<Vec<Cell>> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows,
      Err(err) => {
         write(Level::Warn, &format!("{plugin}: reading the cache: {err}"));
         Vec::new()
      },
   }
}

pub async fn channel_name(plugin: &str, channel: u64) -> Option<String> {
   let found = rows(
      plugin,
      "SELECT json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.type') \
       FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   let row = found.into_iter().next()?;
   let kind = cell_text(row.get(1)).and_then(|kind| kind.parse::<i64>().ok());
   if matches!(kind, Some(1 | 3)) {
      return None;
   }
   cell_text(row.first()).map(|name| format!("#{name}"))
}

pub async fn guild_name(plugin: &str, guild: u64) -> Option<String> {
   let found = rows(
      plugin,
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), json_extract(CAST(v AS TEXT), '$.name') \
       FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await;
   let row = found.into_iter().next()?;
   cell_text(row.first()).or_else(|| cell_text(row.get(1)))
}

pub async fn place_title(plugin: &str, channel: u64, what: &str) -> String {
   match channel_name(plugin, channel).await {
      Some(name) => format!("{what} in {name}"),
      None => format!("{what} in this chat"),
   }
}
