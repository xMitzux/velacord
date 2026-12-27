use std::collections::BTreeMap;

use crate::{
   ToJson,
   velacord::plugin::{
      host::current_user,
      json::Value,
      log::{
         Level,
         write,
      },
      storage,
      stores::{
         Cell,
         sql,
      },
   },
};

const CDN: &str = "https://cdn.discordapp.com";
const SNAPSHOT: &str = "snapshot:";
const MOST_READS: usize = 3;

const FRIEND: i64 = 1;
const REQUEST: i64 = 3;

const PEOPLE_QUERY: &str = "SELECT CAST(json_extract(CAST(r.v AS TEXT), '$.user_id') AS TEXT), \
   CAST(json_extract(CAST(r.v AS TEXT), '$.type') AS TEXT), \
   json_extract(CAST(u.v AS TEXT), '$.global_name'), \
   json_extract(CAST(u.v AS TEXT), '$.username'), \
   json_extract(CAST(u.v AS TEXT), '$.avatar') \
   FROM relationships r LEFT JOIN users u ON u.k = \
   substr('00000000000000000000' || json_extract(CAST(r.v AS TEXT), '$.user_id'), -20)";

const SERVERS_QUERY: &str = "SELECT k, \
   json_extract(CAST(v AS TEXT), '$.properties.name'), \
   json_extract(CAST(v AS TEXT), '$.properties.icon') FROM guilds";

const GROUPS_QUERY: &str = "SELECT CAST(json_extract(CAST(c.v AS TEXT), '$.id') AS TEXT), \
   json_extract(CAST(c.v AS TEXT), '$.name'), \
   json_extract(CAST(c.v AS TEXT), '$.icon'), \
   (SELECT group_concat(COALESCE(json_extract(CAST(u.v AS TEXT), '$.global_name'), \
   json_extract(CAST(u.v AS TEXT), '$.username')), ', ') \
   FROM json_each(CAST(c.v AS TEXT), '$.recipient_ids') e JOIN users u \
   ON u.k = substr('00000000000000000000' || e.value, -20)) \
   FROM channels c WHERE json_extract(CAST(c.v AS TEXT), '$.type') = 3";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
   Friend,
   Request,
   Server,
   Group,
}

pub const COMPARED: [Kind; 3] = [Kind::Friend, Kind::Server, Kind::Group];

impl Kind {
   pub const fn word(self) -> &'static str {
      match self {
         Self::Friend => "Friend",
         Self::Request => "Request",
         Self::Server => "Server",
         Self::Group => "Group",
      }
   }

   pub fn unnamed(self, id: u64) -> String {
      match self {
         Self::Friend | Self::Request => format!("user {id}"),
         Self::Server => format!("server {id}"),
         Self::Group => format!("group {id}"),
      }
   }
}

#[derive(Clone)]
pub struct Entry {
   pub name:    String,
   pub picture: Option<String>,
}

pub type Entries = BTreeMap<u64, Entry>;

#[derive(Clone, Default)]
pub struct Lists {
   friends:  Entries,
   requests: Entries,
   servers:  Entries,
   groups:   Entries,
}

#[derive(velacord_sdk::ToJson)]
struct Snapshot {
   owner:   String,
   at:      u64,
   friends: BTreeMap<String, String>,
   servers: BTreeMap<String, String>,
   groups:  BTreeMap<String, String>,
}

pub struct Saved {
   pub at: u64,
   lists:  Lists,
}

fn filled(text: Option<String>) -> Option<String> {
   text.map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

pub fn person(id: u64, display: Option<String>, username: Option<String>, avatar: Option<String>) -> Entry {
   let name = match (filled(display), filled(username)) {
      (Some(display), Some(username)) => format!("{display} (@{username})"),
      (Some(name), None) | (None, Some(name)) => name,
      (None, None) => Kind::Friend.unnamed(id),
   };
   let picture = filled(avatar).map_or_else(
      || format!("{CDN}/embed/avatars/{}.png", (id >> 22) % 6),
      |avatar| format!("{CDN}/avatars/{id}/{avatar}.png?size=80"),
   );
   Entry {
      name,
      picture: Some(picture),
   }
}

pub fn server(id: u64, name: Option<String>, icon: Option<String>) -> Entry {
   Entry {
      name:    filled(name).unwrap_or_else(|| Kind::Server.unnamed(id)),
      picture: filled(icon).map(|icon| format!("{CDN}/icons/{id}/{icon}.png?size=80")),
   }
}

pub fn group(id: u64, name: Option<String>, icon: Option<String>, people: Option<String>) -> Entry {
   Entry {
      name:    filled(name)
         .or_else(|| filled(people).map(|people| format!("group with {people}")))
         .unwrap_or_else(|| Kind::Group.unnamed(id)),
      picture: filled(icon).map(|icon| format!("{CDN}/channel-icons/{id}/{icon}.png?size=80")),
   }
}

fn text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Null | Cell::Real(_) => None,
   }
}

async fn rows(query: &str) -> Option<Vec<Vec<Option<String>>>> {
   match sql(query.to_owned(), Vec::new()).await {
      Ok(found) => Some(
         found
            .rows
            .iter()
            .map(|row| row.iter().map(|cell| text(Some(cell))).collect())
            .collect(),
      ),
      Err(err) => {
         write(Level::Info, &format!("Discord's lists can't be read yet: {err}"));
         None
      },
   }
}

async fn owner() -> Option<u64> {
   let me = rows("SELECT CAST(v AS TEXT) FROM meta WHERE k = 'me'").await?;
   Value::parse(me.first()?.first()?.as_deref()?)?
      .get("id")?
      .unsigned()
}

impl Lists {
   pub const fn of(&self, kind: Kind) -> &Entries {
      match kind {
         Kind::Friend => &self.friends,
         Kind::Request => &self.requests,
         Kind::Server => &self.servers,
         Kind::Group => &self.groups,
      }
   }

   pub const fn of_mut(&mut self, kind: Kind) -> &mut Entries {
      match kind {
         Kind::Friend => &mut self.friends,
         Kind::Request => &mut self.requests,
         Kind::Server => &mut self.servers,
         Kind::Group => &mut self.groups,
      }
   }

   async fn read_once() -> Option<Self> {
      let mut lists = Self::default();
      for row in rows(PEOPLE_QUERY).await? {
         let mut row = row.into_iter();
         let mut next = || row.next().flatten();
         let (id, kind) = (next(), next());
         let Some(id) = id.and_then(|id| id.parse().ok()) else {
            continue;
         };
         let list = match kind.and_then(|kind| kind.parse().ok()) {
            Some(FRIEND) => &mut lists.friends,
            Some(REQUEST) => &mut lists.requests,
            _ => continue,
         };
         list.insert(id, person(id, next(), next(), next()));
      }
      for row in rows(SERVERS_QUERY).await? {
         let mut row = row.into_iter();
         let mut next = || row.next().flatten();
         if let Some(id) = next().and_then(|id| id.parse().ok()) {
            lists.servers.insert(id, server(id, next(), next()));
         }
      }
      for row in rows(GROUPS_QUERY).await? {
         let mut row = row.into_iter();
         let mut next = || row.next().flatten();
         if let Some(id) = next().and_then(|id| id.parse().ok()) {
            lists.groups.insert(id, group(id, next(), next(), next()));
         }
      }
      Some(lists)
   }

   pub async fn read() -> Option<(u64, Self)> {
      for _ in 0..MOST_READS {
         let before = owner().await?;
         let lists = Self::read_once().await?;
         if owner().await == Some(before) {
            return (current_user() == Some(before)).then_some((before, lists));
         }
      }
      None
   }

   pub fn save(&self, me: u64, at: u64) {
      let names = |kind: Kind| {
         self
            .of(kind)
            .iter()
            .map(|(id, entry)| (id.to_string(), entry.name.clone()))
            .collect()
      };
      let snapshot = Snapshot {
         owner: me.to_string(),
         at,
         friends: names(Kind::Friend),
         servers: names(Kind::Server),
         groups: names(Kind::Group),
      };
      if let Err(err) = storage::set(&format!("{SNAPSHOT}{me}"), &snapshot.to_json()) {
         write(
            Level::Warn,
            &format!("your lists can't be saved: {}", err.name()),
         );
      }
   }
}

impl Saved {
   pub fn load(me: u64) -> Option<Self> {
      let saved = Value::parse(&storage::get(&format!("{SNAPSHOT}{me}"))?)?;
      let owner = saved.get("owner").and_then(|owner| owner.unsigned());
      if owner.is_some_and(|owner| owner != me) {
         return None;
      }
      let entries = |key: &str| {
         saved
            .get(key)
            .map(|list| list.entries())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(id, name)| {
               let entry = Entry {
                  name:    name.text()?,
                  picture: None,
               };
               Some((id.parse().ok()?, entry))
            })
            .collect::<Entries>()
      };
      Some(Self {
         at:    saved.get("at")?.unsigned()?,
         lists: Lists {
            friends:  entries("friends"),
            requests: Entries::new(),
            servers:  entries("servers"),
            groups:   entries("groups"),
         },
      })
   }

   pub const fn of(&self, kind: Kind) -> &Entries {
      self.lists.of(kind)
   }
}
