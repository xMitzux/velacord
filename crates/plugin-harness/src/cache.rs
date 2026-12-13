use std::path::Path;

use rusqlite::Connection;
use serde::{
   Deserialize,
   Serialize,
};

#[derive(Clone, Copy)]
pub enum Table {
   Meta,
   Guilds,
   Channels,
   Users,
   Members,
   Messages,
   Relationships,
}

impl Table {
   const ALL: [Self; 7] = [
      Self::Meta,
      Self::Guilds,
      Self::Channels,
      Self::Users,
      Self::Members,
      Self::Messages,
      Self::Relationships,
   ];

   const fn name(self) -> &'static str {
      match self {
         Self::Meta => "meta",
         Self::Guilds => "guilds",
         Self::Channels => "channels",
         Self::Users => "users",
         Self::Members => "members",
         Self::Messages => "messages",
         Self::Relationships => "relationships",
      }
   }
}

pub fn key(id: u64) -> String {
   format!("{id:020}")
}

pub fn key_in(server: u64, id: u64) -> String {
   format!("{server:020}:{id:020}")
}

#[derive(Serialize, Deserialize)]
pub struct Me {
   pub id:           String,
   pub username:     String,
   pub bot:          bool,
   pub premium_type: u8,
}

#[derive(Serialize, Deserialize)]
pub struct Properties {}

#[derive(Serialize, Deserialize)]
pub struct Guild {
   pub properties:   Properties,
   pub member_count: u32,
   pub joined_at_ms: u64,
}

#[derive(Serialize, Deserialize)]
pub struct Channel {
   pub id:       String,
   pub guild_id: Option<String>,
   pub nsfw:     bool,
   #[serde(rename = "type")]
   pub kind:     u8,
   pub flags:    u64,
   pub position: u32,
}

#[derive(Serialize, Deserialize)]
pub struct User {
   pub id:            String,
   pub username:      String,
   pub global_name:   Option<String>,
   pub discriminator: String,
   pub bot:           bool,
   pub system:        bool,
}

#[derive(Serialize, Deserialize)]
pub struct Member {
   pub user_id:                      String,
   pub nick:                         Option<String>,
   pub communication_disabled_until: Option<String>,
   pub roles:                        Vec<String>,
   pub deaf:                         bool,
   pub mute:                         bool,
   pub pending:                      bool,
   pub flags:                        u64,
}

#[derive(Serialize, Deserialize)]
pub struct Relationship {
   pub user_id: String,
   #[serde(rename = "type")]
   pub kind:    u8,
}

pub struct Row(pub Table, pub String, pub String);

impl Row {
   pub fn new<T: Serialize>(table: Table, key: String, value: &T) -> serde_json::Result<Self> {
      Ok(Self(table, key, serde_json::to_string(value)?))
   }
}

pub fn write(database: &Path, rows: &[Row]) -> rusqlite::Result<()> {
   let mut cache = Connection::open(database)?;
   let all = cache.transaction()?;
   for table in Table::ALL {
      let name = table.name();
      all.execute_batch(&format!(
         "DROP TABLE IF EXISTS {name}; CREATE TABLE {name} (k TEXT PRIMARY KEY NOT NULL, v BLOB \
          NOT NULL) WITHOUT ROWID;"
      ))?;
   }
   for Row(table, key, value) in rows {
      all.execute(
         &format!("INSERT INTO {} (k, v) VALUES (?1, ?2)", table.name()),
         (key, value.as_bytes()),
      )?;
   }
   all.commit()
}
