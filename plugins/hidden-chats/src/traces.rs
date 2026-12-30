use std::collections::{
   BTreeMap,
   BTreeSet,
};

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   desktop,
   events,
   names,
   past,
};

use crate::STATE;

pub const FRIEND: u64 = 1;
const DM_KEYS: &str = "00000000000000000000:%";
const DELETE_CHUNK: usize = 100;

pub async fn private_channels() -> (BTreeMap<u64, Vec<u64>>, BTreeSet<u64>) {
   let mut private = BTreeMap::new();
   let mut groups = BTreeSet::new();
   for row in past::rows("SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS TEXT), '$.recipient_ids') \
       FROM channels WHERE k LIKE ?", vec![DM_KEYS.to_owned()])
   .await
   {
      let Some(id) = row.id(0) else {
         continue;
      };
      let people = row.tree(2)
         .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
         .unwrap_or_default();
      if row.id(1) == Some(3) {
         groups.insert(id);
      }
      private.insert(id, people);
   }
   (private, groups)
}

pub async fn guild_ids() -> Vec<u64> {
   past::rows("SELECT k FROM guilds", Vec::new())
      .await
      .iter()
      .filter_map(|row| row.id(0))
      .collect()
}

pub async fn friend_ids() -> BTreeSet<u64> {
   let friends = names::friends().await;
   friends.unwrap_or_default().into_iter().collect()
}

pub async fn server_channels(guilds: &[u64]) -> BTreeMap<u64, u64> {
   let mut channels = BTreeMap::new();
   for guild in guilds {
      for row in past::rows("SELECT substr(k, 22) FROM channels WHERE k LIKE ?", vec![
         format!("{guild:020}:%"),
      ])
      .await
      {
         if let Some(id) = row.id(0) {
            channels.insert(id, *guild);
         }
      }
   }
   channels
}

async fn stored_json(query: &str, key: String) -> Option<Tree> {
   let found = past::rows(query, vec![key]).await;
   found.first()?.tree(0)
}

async fn user_json(user: u64) -> Option<String> {
   stored_json(
      "SELECT CAST(v AS TEXT) FROM users WHERE k = ? LIMIT 1",
      format!("{user:020}"),
   )
   .await
   .map(|user| user.json(false))
}

async fn channel_json(channel: u64) -> Option<String> {
   let json = stored_json(
      "SELECT CAST(v AS TEXT) FROM channels WHERE k = ? LIMIT 1",
      format!("{:020}:{channel:020}", 0),
   )
   .await?;
   let has_users = json
      .at("recipients")
      .is_some_and(|users| users.sort() == Kind::List && !users.items().is_empty());
   if !has_users {
      let people = json
         .at("recipient_ids")
         .map(|ids| {
            ids.items()
               .iter()
               .filter_map(Tree::as_id)
               .collect::<Vec<_>>()
         })
         .unwrap_or_default();
      let mut users = Vec::new();
      for person in people {
         if let Some(user) = user_json(person).await {
            users.push(user);
         }
      }
      json.change("recipients", &format!("[{}]", users.join(",")));
   }
   Some(json.json(false))
}

async fn friend_json(user: u64) -> Option<String> {
   let json = stored_json(
      "SELECT CAST(v AS TEXT) FROM relationships WHERE k = ? LIMIT 1",
      format!("{user:020}"),
   )
   .await?;
   if json.at("user").is_none()
      && let Some(person) = user_json(user).await
   {
      json.change("user", &person);
   }
   if json.at("id").is_none() {
      json.change("id", &format!("\"{user}\""));
   }
   Some(json.json(false))
}

fn send(event: &str, json: &str) -> bool {
   match events::feed(event, json) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("{event}: {err:?}"));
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
         if state.hidden.contains(&channel)
            || people.iter().any(|person| state.hidden.contains(person))
         {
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
      let found = past::rows(
         "SELECT substr(k, 22) FROM messages WHERE k > ? AND k < ?",
         vec![format!("{channel:020}:"), format!("{channel:020};")],
      )
      .await;
      let ids = found
         .iter()
         .filter_map(|row| row.id(0))
         .map(|id| format!("\"{id}\""))
         .collect::<Vec<_>>();
      if ids.is_empty() {
         continue;
      }
      dropped += 1;
      let guild = guild.map_or_else(String::new, |guild| format!(",\"guild_id\":\"{guild}\""));
      for chunk in ids.chunks(DELETE_CHUNK) {
         let json = format!(
            "{{\"ids\":[{}],\"channel_id\":\"{channel}\"{guild}}}",
            chunk.join(",")
         );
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
         if state.hidden.contains(&channel)
            || people.iter().any(|person| state.hidden.contains(person))
         {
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
      desktop::clean_logs(ids).await;
   }
}
