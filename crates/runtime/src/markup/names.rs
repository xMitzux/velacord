use std::{
   collections::HashMap,
   path::Path,
};

use serde_json::Value;

use super::{
   Markup,
   Mention,
};
use crate::store::{
   self,
   Cell,
};

const MOST_CHANNELS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Server {
   Unknown,
   Direct,
   In(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Role {
   pub color: Option<u32>,
   pub name:  String,
}

impl Role {
   fn of(role: &Value) -> Option<(u64, Self)> {
      let id = match &role["id"] {
         Value::String(id) => id.parse().ok()?,
         id => id.as_u64()?,
      };
      let color = role["colors"].get("primary_color");
      let color = color.unwrap_or(&role["color"]).as_u64();
      let color = color.and_then(|color| u32::try_from(color).ok());
      Some((id, Self {
         color: color.filter(|&color| color != 0),
         name:  role["name"].as_str()?.to_owned(),
      }))
   }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnownNames {
   pub channels: HashMap<u64, String>,
   pub roles:    HashMap<u64, Role>,
   pub users:    HashMap<u64, String>,
}

impl KnownNames {
   #[must_use]
   pub fn label(&self, mention: Mention) -> String {
      let (sign, name) = match mention {
         Mention::Everyone => ('@', Some("everyone")),
         Mention::Here => ('@', Some("here")),
         Mention::User(id) => {
            let name = self.users.get(&id).map(String::as_str);
            ('@', name.or(Some("unknown-user")))
         },
         Mention::Channel(id) => ('#', self.channels.get(&id).map(String::as_str)),
         Mention::Role(id) => {
            let role = self.roles.get(&id).map(|role| role.name.as_str());
            let name = role.unwrap_or("deleted-role");
            ('@', name.strip_prefix('@').or(Some(name)))
         },
      };
      format!("{sign}{}", name.unwrap_or("unknown"))
   }

   #[must_use]
   pub fn color(&self, mention: Mention) -> Option<u32> {
      let Mention::Role(id) = mention else {
         return None;
      };
      self.roles.get(&id).and_then(|role| role.color)
   }

   #[must_use]
   pub fn read(database: &Path, mentions: &[Mention], guild: Option<u64>) -> Self {
      let cache = Cache(database);
      let users = picked(mentions, |mention| {
         match mention {
            Mention::User(id) => Some(id),
            _ => None,
         }
      });
      let mut channels = picked(mentions, |mention| {
         match mention {
            Mention::Channel(id) => Some(id),
            _ => None,
         }
      });
      channels.truncate(MOST_CHANNELS);
      let roles = mentions
         .iter()
         .any(|mention| matches!(mention, Mention::Role(_)));

      let mut names = Self {
         channels: cache.channels(&channels),
         roles:    HashMap::new(),
         users:    cache.users(&users),
      };
      if let Some(guild) = guild {
         names.users.extend(cache.nicknames(guild, &users));
         if roles {
            names.roles = cache.roles(guild);
         }
      }
      names
   }
}

fn picked(mentions: &[Mention], wanted: fn(Mention) -> Option<u64>) -> Vec<u64> {
   mentions.iter().copied().filter_map(wanted).collect()
}

struct Cache<'a>(&'a Path);

fn words(cell: &Cell) -> Option<&str> {
   cell.text().filter(|text| !text.is_empty())
}

fn key(id: u64) -> String {
   format!("{id:020}")
}

fn last_part(key: &str) -> Option<u64> {
   key.rsplit(':').next()?.parse().ok()
}

impl Cache<'_> {
   fn rows(&self, sql: &str, keys: &[String]) -> Vec<Vec<Cell>> {
      if keys.is_empty() {
         return Vec::new();
      }
      let marks = vec!["?"; keys.len()].join(",");
      let found = store::query(self.0, &sql.replace("(?)", &format!("({marks})")), keys);
      found.map_or_else(
         |err| {
            log::debug!("names in a message: {err}");
            Vec::new()
         },
         |found| found.rows,
      )
   }

   fn named(&self, sql: &str, keys: &[String]) -> HashMap<u64, String> {
      let mut names = HashMap::new();
      for row in self.rows(sql, keys) {
         let id = row.first().and_then(words).and_then(last_part);
         let name = row.iter().skip(1).find_map(words);
         if let (Some(id), Some(name)) = (id, name) {
            names.entry(id).or_insert_with(|| name.to_owned());
         }
      }
      names
   }

   fn users(&self, ids: &[u64]) -> HashMap<u64, String> {
      let keys = ids.iter().copied().map(key).collect::<Vec<_>>();
      self.named(
         "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), \
          '$.username') FROM users WHERE k IN (?)",
         &keys,
      )
   }

   fn nicknames(&self, guild: u64, ids: &[u64]) -> HashMap<u64, String> {
      let guild = key(guild);
      let keys = ids.iter().map(|&id| format!("{guild}:{}", key(id)));
      self.named(
         "SELECT k, json_extract(CAST(v AS TEXT), '$.nick') FROM members WHERE k IN (?)",
         &keys.collect::<Vec<_>>(),
      )
   }

   fn channels(&self, ids: &[u64]) -> HashMap<u64, String> {
      let keys = ids.iter().copied().map(key).collect::<Vec<_>>();
      self.named(
         "SELECT k, json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE substr(k, -20) IN \
          (?)",
         &keys,
      )
   }

   fn roles(&self, guild: u64) -> HashMap<u64, Role> {
      let rows = self.rows(
         "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k IN (?) LIMIT 1",
         &[key(guild)],
      );
      let roles = rows.first().and_then(|row| words(row.first()?));
      match roles.and_then(|roles| serde_json::from_str(roles).ok()) {
         Some(Value::Array(roles)) => roles.iter().filter_map(Role::of).collect(),
         Some(Value::Object(roles)) => roles.values().filter_map(Role::of).collect(),
         _ => HashMap::new(),
      }
   }

   fn place_of(&self, table: &str, id: u64) -> Option<u64> {
      let sql = format!("SELECT k FROM {table} WHERE k LIKE (?) LIMIT 1");
      let rows = self.rows(&sql, &[format!("%:{}", key(id))]);
      let (place, _) = rows.first()?.first()?.text()?.split_once(':')?;
      place.parse().ok()
   }
}

#[must_use]
pub fn channel_guild(database: &Path, channel: u64) -> Option<u64> {
   Cache(database)
      .place_of("channels", channel)
      .filter(|&guild| guild != 0)
}

#[must_use]
pub fn message_place(database: &Path, id: u64) -> Option<(u64, Option<u64>)> {
   let channel = Cache(database).place_of("messages", id)?;
   Some((channel, channel_guild(database, channel)))
}

#[must_use]
pub fn names_for(markup: &Markup, id: u64, server: Server) -> KnownNames {
   let mut mentions = markup.mentions();
   mentions.retain(|mention| !matches!(mention, Mention::Everyone | Mention::Here));
   if mentions.is_empty() {
      return KnownNames::default();
   }
   let files = crate::state().map(crate::State::files_dir);
   let Some(database) = files.and_then(|files| store::database(&files).ok()) else {
      return KnownNames::default();
   };
   let guild = match server {
      Server::In(guild) => Some(guild),
      Server::Direct => None,
      Server::Unknown => message_place(&database, id).and_then(|(_, guild)| guild),
   };
   KnownNames::read(&database, &mentions, guild)
}
