use std::collections::{
   BTreeMap,
   BTreeSet,
};

use crate::{
   STATE,
   velacord::plugin::{
      json::{
         Kind,
         Value as Json,
      },
      log::{
         Level,
         write,
      },
      rewrite::enqueue,
      stores::{
         Cell,
         sql,
      },
      system::scrub_logs,
   },
};

pub const FRIEND: u64 = 1;
const DM_KEYS: &str = "00000000000000000000:%";
const DELETE_CHUNK: usize = 100;

pub fn id_of(value: &Json) -> Option<u64> {
   value.unsigned().or_else(|| value.text().and_then(|text| text.trim().parse().ok()))
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   cell_text(cell)?.trim().parse().ok()
}

async fn rows(query: &str, args: Vec<String>) -> Vec<Vec<Cell>> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows,
      Err(err) => {
         write(Level::Warn, &format!("reading Discord's cache: {err}"));
         Vec::new()
      },
   }
}

pub async fn private_channels() -> (BTreeMap<u64, Vec<u64>>, BTreeSet<u64>) {
   let mut private = BTreeMap::new();
   let mut groups = BTreeSet::new();
   for row in rows(
      "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS TEXT), '$.recipient_ids') \
       FROM channels WHERE k LIKE ?",
      vec![DM_KEYS.to_owned()],
   )
   .await
   {
      let Some(id) = cell_id(row.first()) else {
         continue;
      };
      let people = cell_text(row.get(2))
         .and_then(|list| Json::parse(&list))
         .map(|list| list.items().iter().filter_map(id_of).collect())
         .unwrap_or_default();
      if cell_id(row.get(1)) == Some(3) {
         groups.insert(id);
      }
      private.insert(id, people);
   }
   (private, groups)
}

pub async fn guild_ids() -> Vec<u64> {
   rows("SELECT k FROM guilds", Vec::new())
      .await
      .iter()
      .filter_map(|row| cell_id(row.first()))
      .collect()
}

pub async fn friend_ids() -> BTreeSet<u64> {
   rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM relationships",
      Vec::new(),
   )
   .await
   .iter()
   .filter(|row| cell_id(row.get(1)) == Some(FRIEND))
   .filter_map(|row| cell_id(row.first()))
   .collect()
}

pub async fn server_channels(guilds: &[u64]) -> BTreeMap<u64, u64> {
   let mut channels = BTreeMap::new();
   for guild in guilds {
      for row in rows(
         "SELECT substr(k, 22) FROM channels WHERE k LIKE ?",
         vec![format!("{guild:020}:%")],
      )
      .await
      {
         if let Some(id) = cell_id(row.first()) {
            channels.insert(id, *guild);
         }
      }
   }
   channels
}

async fn stored_json(query: &str, key: String) -> Option<Json> {
   let found = rows(query, vec![key]).await;
   Json::parse(&cell_text(found.first()?.first())?)
}

async fn user_json(user: u64) -> Option<String> {
   stored_json("SELECT CAST(v AS TEXT) FROM users WHERE k = ? LIMIT 1", format!("{user:020}"))
      .await
      .map(|user| user.to_text())
}

async fn channel_json(channel: u64) -> Option<String> {
   let json = stored_json(
      "SELECT CAST(v AS TEXT) FROM channels WHERE k = ? LIMIT 1",
      format!("{:020}:{channel:020}", 0),
   )
   .await?;
   let has_users = json
      .get("recipients")
      .is_some_and(|users| users.kind() == Kind::Array && !users.items().is_empty());
   if !has_users {
      let people = json
         .get("recipient_ids")
         .map(|ids| ids.items().iter().filter_map(id_of).collect::<Vec<_>>())
         .unwrap_or_default();
      let mut users = Vec::new();
      for person in people {
         if let Some(user) = user_json(person).await {
            users.push(user);
         }
      }
      json.set("recipients", &format!("[{}]", users.join(",")));
   }
   Some(json.to_text())
}

async fn friend_json(user: u64) -> Option<String> {
   let json = stored_json(
      "SELECT CAST(v AS TEXT) FROM relationships WHERE k = ? LIMIT 1",
      format!("{user:020}"),
   )
   .await?;
   if json.get("user").is_none()
      && let Some(person) = user_json(user).await
   {
      json.set("user", &person);
   }
   if json.get("id").is_none() {
      json.set("id", &format!("\"{user}\""));
   }
   Some(json.to_text())
}

fn send(event: &str, json: &str) -> bool {
   match enqueue(event, json) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("{event}: {err:?}"));
         false
      },
   }
}

pub async fn remove_private(channels: &[u64]) {
   for &channel in channels {
      let known = STATE.with_borrow(|state| state.removed_channels.get(&channel).cloned());
      let json = match known {
         Some(json) => Some(json),
         None => channel_json(channel).await,
      };
      let Some(json) = json else {
         continue;
      };
      if send("CHANNEL_DELETE", &json) {
         STATE.with_borrow_mut(|state| state.removed_channels.insert(channel, json));
      }
   }
}

pub async fn remove_friends(friends: &[u64]) {
   for &friend in friends {
      if STATE.with_borrow(|state| state.removed_friends.contains_key(&friend)) {
         continue;
      }
      let Some(json) = friend_json(friend).await else {
         continue;
      };
      if send("RELATIONSHIP_REMOVE", &json) {
         STATE.with_borrow_mut(|state| state.removed_friends.insert(friend, json));
      }
   }
}

pub fn restore_private() {
   let (channels, friends) = STATE.with_borrow_mut(|state| {
      (
         std::mem::take(&mut state.removed_channels),
         std::mem::take(&mut state.removed_friends),
      )
   });
   for json in channels.values() {
      send("CHANNEL_CREATE", json);
   }
   for json in friends.values() {
      send("RELATIONSHIP_ADD", json);
   }
}

fn protected_channels() -> Vec<(u64, Option<u64>)> {
   STATE.with_borrow(|state| {
      let mut all = BTreeMap::new();
      for (&channel, people) in &state.private {
         if state.hidden.contains(&channel) || people.iter().any(|person| state.hidden.contains(person)) {
            all.insert(channel, None);
         }
      }
      for (&channel, &guild) in &state.server_channels {
         all.insert(channel, Some(guild));
      }
      for &id in &state.hidden {
         all.entry(id).or_insert(None);
      }
      all.into_iter().collect()
   })
}

pub async fn forget_messages() -> usize {
   let mut dropped = 0;
   for (channel, guild) in protected_channels() {
      let found = rows(
         "SELECT substr(k, 22) FROM messages WHERE k > ? AND k < ?",
         vec![format!("{channel:020}:"), format!("{channel:020};")],
      )
      .await;
      let ids = found
         .iter()
         .filter_map(|row| cell_id(row.first()))
         .map(|id| format!("\"{id}\""))
         .collect::<Vec<_>>();
      if ids.is_empty() {
         continue;
      }
      dropped += 1;
      let guild = guild.map_or_else(String::new, |guild| format!(",\"guild_id\":\"{guild}\""));
      for chunk in ids.chunks(DELETE_CHUNK) {
         let json = format!("{{\"ids\":[{}],\"channel_id\":\"{channel}\"{guild}}}", chunk.join(","));
         if !send("MESSAGE_DELETE_BULK", &json) {
            return dropped;
         }
      }
   }
   dropped
}

pub fn trace_ids() -> Vec<String> {
   let mut ids = BTreeSet::new();
   STATE.with_borrow(|state| {
      ids.extend(state.hidden.iter().copied());
      ids.extend(state.server_channels.keys().copied());
      for (&channel, people) in &state.private {
         if state.hidden.contains(&channel) || people.iter().any(|person| state.hidden.contains(person)) {
            ids.insert(channel);
         }
      }
   });
   ids.into_iter()
      .map(|id| id.to_string())
      .filter(|id| (15..=21).contains(&id.len()))
      .collect()
}

pub async fn scrub() {
   let ids = trace_ids();
   if !ids.is_empty() {
      scrub_logs(ids).await;
   }
}
