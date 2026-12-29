use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Tree,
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
const NAME_LIMIT: usize = 3000;

#[derive(Clone, Default)]
pub struct ChannelInfo {
   pub kind:  Option<i64>,
   pub name:  Option<String>,
   pub guild: Option<u64>,
}

thread_local! {
   static USERS: RefCell<HashMap<u64, String>> = RefCell::default();
   static SERVERS: RefCell<HashMap<u64, String>> = RefCell::default();
   static CHANNELS: RefCell<HashMap<u64, ChannelInfo>> = RefCell::default();
}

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

pub async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   rows(query, args)
      .await
      .into_iter()
      .next()
      .unwrap_or_default()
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

pub fn name_in(user: &Tree) -> Option<String> {
   ["global_name", "username"].into_iter().find_map(|key| {
      user
         .field(key)
         .and_then(|name| name.as_text())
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

pub async fn channel_info(channel: u64) -> ChannelInfo {
   if let Some(info) = CHANNELS.with_borrow(|channels| channels.get(&channel).cloned()) {
      return info;
   }
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS TEXT), '$.name'), \
       json_extract(CAST(v AS TEXT), '$.guild_id'), json_extract(CAST(v AS TEXT), '$.user_limit') \
       FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   let info = ChannelInfo {
      kind:  cell_text(row.first()).and_then(|kind| kind.parse().ok()),
      name:  cell_text(row.get(1)),
      guild: cell_text(row.get(2)).and_then(|guild| guild.parse().ok()),
   };
   if info.kind.is_some() {
      CHANNELS.with_borrow_mut(|channels| remember(channels, channel, info.clone()));
   }
   info
}

pub async fn place_label(channel: u64, guild: Option<u64>) -> String {
   let info = channel_info(channel).await;
   let guild = guild.or(info.guild);
   match (info.name, guild) {
      (Some(name), Some(guild)) => {
         match server_name(guild).await {
            Some(server) => format!("{name} \u{b7} {server}"),
            None => name,
         }
      },
      (Some(name), None) => name,
      (None, Some(guild)) => {
         match server_name(guild).await {
            Some(server) => format!("a channel in {server}"),
            None => "a channel".to_owned(),
         }
      },
      (None, None) => "a private call".to_owned(),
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

pub fn id(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

pub fn text(json: &Tree, key: &str) -> Option<String> {
   json
      .field(key)?
      .as_text()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

pub fn truthy(json: &Tree, key: &str) -> bool {
   json
      .field(key)
      .and_then(|value| value.as_truth())
      .unwrap_or(false)
}

pub fn id_list(text: &str) -> HashSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}
