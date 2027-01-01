use std::path::Path;

use rusqlite::Connection;
use serde_json::{
   Value,
   json,
};

use crate::world::{
   ME,
   World,
   username,
};

const TABLES: [&str; 8] = [
   "meta",
   "guilds",
   "channels",
   "users",
   "members",
   "messages",
   "relationships",
   "user_settings_proto",
];

const ROOM: u8 = 0;
const DM: u8 = 1;
const GROUP: u8 = 3;

struct Row {
   table: &'static str,
   key:   String,
   value: Value,
}

const fn row(table: &'static str, key: String, value: Value) -> Row {
   Row { table, key, value }
}

fn key(id: u64) -> String {
   format!("{id:020}")
}

fn key_within(server: u64, id: u64) -> String {
   format!("{server:020}:{id:020}")
}

fn rows(world: &World) -> Vec<Row> {
   let me = json!({ "id": ME.to_string(), "username": "me", "bot": false, "premium_type": 2 });
   let mut rows = vec![row("meta", "me".to_owned(), me)];

   for person in &world.people {
      let id = person.id.to_string();
      let user = json!({
         "id": id,
         "username": username(person.id),
         "global_name": person.shown_as,
         "discriminator": "0",
         "bot": false,
         "system": false,
      });
      rows.push(row("users", key(person.id), user));
      if let Some(bond) = person.bond {
         let bond = json!({ "user_id": id, "type": bond as u8 });
         rows.push(row("relationships", key(person.id), bond));
      }
   }

   for server in &world.servers {
      let guild =
         json!({ "properties": {}, "member_count": server.members.len(), "joined_at_ms": 0 });
      rows.push(row("guilds", key(server.id), guild));
      for member in &server.members {
         let place = key_within(server.id, member.person);
         let member = json!({
            "user_id": member.person.to_string(),
            "nick": member.nick,
            "communication_disabled_until": member.timed_out_until,
            "roles": [],
            "deaf": false,
            "mute": false,
            "pending": false,
            "flags": 0,
         });
         rows.push(row("members", place, member));
      }
      rows.extend(
         server
            .channels
            .iter()
            .map(|id| channel(Some(server.id), *id, ROOM)),
      );
   }
   rows.extend(world.dms.iter().map(|id| channel(None, *id, DM)));
   rows.extend(world.groups.iter().map(|id| channel(None, *id, GROUP)));
   rows
}

fn channel(server: Option<u64>, id: u64, kind: u8) -> Row {
   let value = json!({
      "id": id.to_string(),
      "guild_id": server.map(|server| server.to_string()),
      "type": kind,
      "nsfw": false,
      "flags": 0,
      "position": 0,
   });
   row("channels", key_within(server.unwrap_or(0), id), value)
}

pub fn write(world: &World, file: &Path) -> rusqlite::Result<()> {
   let mut cache = Connection::open(file)?;
   let change = cache.transaction()?;
   for table in TABLES {
      change.execute_batch(&format!(
         "DROP TABLE IF EXISTS {table};
          CREATE TABLE {table} (k TEXT PRIMARY KEY NOT NULL, v BLOB NOT NULL) WITHOUT ROWID;"
      ))?;
   }
   for Row { table, key, value } in rows(world) {
      let insert = format!("INSERT INTO {table} (k, v) VALUES (?1, ?2)");
      change.execute(&insert, (key, value.to_string().into_bytes()))?;
   }
   if let Some(settings) = world.saved_settings() {
      change.execute(
         "INSERT INTO user_settings_proto (k, v) VALUES ('settings.preloaded', ?1)",
         [settings],
      )?;
   }
   change.commit()
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::world::Bond;

   #[test]
   fn a_channel_is_kept_under_its_server_and_a_dm_under_none() {
      let mut world = World::default();
      let server = world.with_new_server();
      let room = world.with_new_channel(server);
      let dm = world.open_dm();
      let group = world.open_group();
      let friend = world.add_person();
      world.person(friend).bond = Some(Bond::Friend);
      world.add_member(server, friend).nick = Some("Nick".to_owned());

      let rows = rows(&world);
      let find = |table: &str, key: &str| {
         let row = rows.iter().find(|row| row.table == table && row.key == key);
         &row.unwrap_or_else(|| panic!("{table} has no {key}")).value
      };
      assert_eq!(find("channels", &key_within(server, room))["type"], 0);
      assert_eq!(find("channels", &key_within(0, dm))["type"], 1);
      assert_eq!(find("channels", &key_within(0, group))["type"], 3);
      assert_eq!(find("members", &key_within(server, friend))["nick"], "Nick");
      assert_eq!(find("relationships", &key(friend))["type"], 1);
      assert_eq!(find("guilds", &key(server))["member_count"], 1);
   }
}
