use std::{
   cell::RefCell,
   collections::HashSet,
};

use crate::{
   FromJson,
   ToJson,
   app,
   clock::MINUTE,
   data::Tree,
   past,
   recent::Recent,
   wording::filled,
};

pub const DM: i64 = 1;
pub const GROUP_CHAT: i64 = 3;
pub const FRIEND: i64 = 1;
pub const BLOCKED: i64 = 2;
pub const ASKS_ME: i64 = 3;
pub const ASKED_BY_ME: i64 = 4;

const KEPT: usize = 3000;
const STALE: u64 = 10 * MINUTE;
const SOMEONE: &str = "Someone";

const PEOPLE_AT_ONCE: usize = 4000;
const PERSON: &str = "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), \
                      json_extract(CAST(v AS TEXT), '$.username'), json_extract(CAST(v AS TEXT), \
                      '$.avatar') FROM users WHERE k IN (SELECT value FROM json_each(?))";
const SERVER: &str = "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
                      json_extract(CAST(v AS TEXT), '$.name') FROM guilds WHERE k = ? LIMIT 1";
const CHANNEL: &str = "SELECT json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS \
                       TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.guild_id') FROM \
                       channels WHERE k LIKE ? LIMIT 1";
const CHAT: &str = "SELECT json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS TEXT), \
                    '$.name'), json_extract(CAST(v AS TEXT), '$.recipient_ids'), \
                    json_extract(CAST(v AS TEXT), '$.recipients') FROM channels WHERE k LIKE ? \
                    LIMIT 1";
const GROUP_CHATS: &str = "SELECT substr(k, 22) FROM channels WHERE k LIKE \
                           '00000000000000000000:%' AND json_extract(CAST(v AS TEXT), '$.type') = \
                           3";
const ROLES: &str =
   "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k = ? LIMIT 1";
const TIES: &str = "SELECT k, json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS \
                    TEXT), '$.user_ignored') FROM relationships";

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Channel {
   pub kind:  Option<i64>,
   pub name:  Option<String>,
   pub guild: Option<u64>,
}

#[derive(Clone, Default, Debug, FromJson)]
pub struct Person {
   pub id:          Option<u64>,
   pub global_name: Option<String>,
   pub username:    Option<String>,
   pub avatar:      Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tie {
   pub user:    u64,
   pub kind:    i64,
   pub ignored: bool,
}

impl Person {
   #[must_use]
   pub fn full(&self) -> Option<String> {
      let shown = self.global_name.clone().and_then(filled);
      both(shown, self.username.clone().and_then(filled))
   }

   #[must_use]
   pub fn picture(&self) -> Option<String> {
      let hash = self.avatar.clone().and_then(filled)?;
      Some(format!(
         "https://cdn.discordapp.com/avatars/{}/{hash}.png?size=128",
         self.id?
      ))
   }

   #[must_use]
   pub fn name(&self) -> Option<String> {
      first([self.global_name.clone(), self.username.clone()])
   }
}

struct Fresh<T> {
   since: u64,
   kept:  Recent<T>,
}

impl<T: Clone> Fresh<T> {
   fn new() -> Self {
      Self {
         since: 0,
         kept:  Recent::new(KEPT),
      }
   }

   fn get(&mut self, id: u64, now: u64) -> Option<T> {
      if now.saturating_sub(self.since) > STALE {
         *self = Self {
            since: now,
            ..Self::new()
         };
      }
      self.kept.get(id).cloned()
   }
}

thread_local! {
   static PEOPLE: RefCell<Recent<String>> = RefCell::new(Recent::new(KEPT));
   static SERVERS: RefCell<Fresh<String>> = RefCell::new(Fresh::new());
   static CHANNELS: RefCell<Fresh<Channel>> = RefCell::new(Fresh::new());
}

pub(crate) fn first(names: impl IntoIterator<Item = Option<String>>) -> Option<String> {
   names.into_iter().flatten().find_map(filled)
}

#[must_use]
pub fn of(user: &Tree) -> Option<String> {
   user.read::<Person>()?.name()
}

#[must_use]
pub fn author(message: &Tree) -> String {
   let author = message.at("author");
   author
      .and_then(|author| of(&author))
      .unwrap_or_else(|| SOMEONE.to_owned())
}

#[must_use]
pub fn speaker(message: &Tree) -> String {
   let nick = message.word("member/nick");
   nick.unwrap_or_else(|| author(message))
}

#[must_use]
pub fn both(shown: Option<String>, username: Option<String>) -> Option<String> {
   let username = username.filter(|name| !name.is_empty());
   let shown = shown.filter(|name| !name.is_empty() && username.as_ref() != Some(name));
   let handle = username.map(|name| format!("@{name}"));
   match (shown, handle) {
      (Some(shown), Some(handle)) => Some(format!("{shown} ({handle})")),
      (shown, handle) => shown.or(handle),
   }
}

pub fn learn(user: u64, name: &str) {
   if !name.is_empty() {
      PEOPLE.with_borrow_mut(|people| people.keep(user, name.to_owned()));
   }
}

#[must_use]
pub fn known(user: u64) -> Option<String> {
   PEOPLE.with_borrow(|people| people.get(user).cloned())
}

pub async fn person(user: u64) -> String {
   find_person(user)
      .await
      .unwrap_or_else(|| SOMEONE.to_owned())
}

pub async fn find_person(user: u64) -> Option<String> {
   if let Some(name) = known(user) {
      return Some(name);
   }
   let name = profile(user).await?.name()?;
   learn(user, &name);
   Some(name)
}

pub async fn people(users: &[u64]) -> Vec<Person> {
   let mut found = Vec::new();
   for some in users.chunks(PEOPLE_AT_ONCE) {
      let keys: Vec<String> = some.iter().map(|user| key(*user)).collect();
      let rows = past::rows(PERSON, vec![keys.to_json()]).await;
      found.extend(rows.iter().map(|row| {
         Person {
            id:          row.id(0),
            global_name: row.text(1),
            username:    row.text(2),
            avatar:      row.text(3),
         }
      }));
   }
   found
}

pub async fn profile(user: u64) -> Option<Person> {
   people(&[user]).await.pop()
}

pub async fn server(guild: u64) -> Option<String> {
   if let Some(name) = SERVERS.with_borrow_mut(|servers| servers.get(guild, app::clock())) {
      return Some(name);
   }
   let name = text_that_comes_first(SERVER, key(guild)).await?;
   SERVERS.with_borrow_mut(|servers| servers.kept.keep(guild, name.clone()));
   Some(name)
}

pub async fn channel(id: u64) -> Channel {
   if let Some(known) = CHANNELS.with_borrow_mut(|channels| channels.get(id, app::clock())) {
      return known;
   }
   let row = past::first(CHANNEL, vec![format!("%:{}", key(id))]).await;
   let found = Channel {
      kind:  row.number(0),
      name:  row.text(1),
      guild: row.number(2),
   };
   if found.kind.is_some() {
      CHANNELS.with_borrow_mut(|channels| channels.kept.keep(id, found.clone()));
   }
   found
}

pub async fn group_chats() -> HashSet<u64> {
   let groups = past::rows(GROUP_CHATS, Vec::new()).await;
   groups.iter().filter_map(|row| row.id(0)).collect()
}

pub fn forget_channel(id: u64) {
   CHANNELS.with_borrow_mut(|channels| channels.kept.forget(id));
}

pub async fn place(id: u64, guild: Option<u64>) -> String {
   let found = channel(id).await;
   let guild = guild.or(found.guild);
   let server = match guild {
      Some(guild) => server(guild).await,
      None => None,
   };
   match (found.name, server, guild) {
      (Some(name), Some(server), _) => format!("{name} \u{b7} {server}"),
      (Some(name), None, _) => name,
      (None, Some(server), _) => format!("a channel in {server}"),
      (None, None, Some(_)) => "a channel".to_owned(),
      (None, None, None) => "a private call".to_owned(),
   }
}

pub async fn hashed(id: u64) -> Option<String> {
   let found = channel(id).await;
   let private = matches!(found.kind, Some(DM | GROUP_CHAT));
   let name = found.name.filter(|_| !private)?;
   Some(format!("#{name}"))
}

pub async fn titled(id: u64, what: &str) -> String {
   let place = hashed(id).await;
   format!("{what} in {}", place.as_deref().unwrap_or("this chat"))
}

pub async fn chat(id: u64, me: Option<u64>) -> (bool, String) {
   let row = past::first(CHAT, vec![format!("%:{}", key(id))]).await;
   let kind = row.number(0);
   let name = row.text(1);
   if !matches!(kind, Some(DM | GROUP_CHAT)) {
      let name = name.map(|name| format!("#{name}"));
      return (false, name.unwrap_or_else(|| "Unknown channel".to_owned()));
   }
   if kind == Some(GROUP_CHAT)
      && let Some(name) = name
   {
      return (true, name);
   }
   let mut people = members(&row);
   people.retain(|user| Some(*user) != me);
   people.truncate(if kind == Some(DM) { 1 } else { 3 });
   let mut names = Vec::new();
   for user in people {
      names.extend(find_person(user).await);
   }
   let names = names.join(", ");
   let label = match (kind, names.is_empty()) {
      (Some(DM), true) => "Direct message".to_owned(),
      (Some(DM), false) => format!("DM with {names}"),
      (_, true) => "Group DM".to_owned(),
      (_, false) => names,
   };
   (true, label)
}

fn members(chat: &past::Record) -> Vec<u64> {
   let mut people = chat.tree(2).map_or_else(Vec::new, |list| list.ids(""));
   if people.is_empty() {
      people = chat.tree(3).map_or_else(Vec::new, |list| list.people(""));
   }
   people.sort_unstable();
   people.dedup();
   people
}

pub async fn ties() -> Option<Vec<Tie>> {
   let found = past::ask(TIES, Vec::new()).await;
   let found = found.inspect_err(|err| app::note(&format!("reading friends: {err}")));
   let ties = found.ok()?.rows.into_iter().filter_map(|row| {
      Some(Tie {
         user:    row.id(0)?,
         kind:    row.number(1).unwrap_or_default(),
         ignored: row.number(2) == Some(1),
      })
   });
   Some(ties.collect())
}

pub async fn tied(kinds: &[i64]) -> Option<HashSet<u64>> {
   let mut ties = ties().await?;
   ties.retain(|tie| kinds.contains(&tie.kind));
   Some(ties.into_iter().map(|tie| tie.user).collect())
}

pub async fn friends() -> Option<HashSet<u64>> {
   tied(&[FRIEND]).await
}

pub async fn roles(guild: u64, member: u64) -> HashSet<u64> {
   past::first(ROLES, vec![format!("{}:{}", key(guild), key(member))])
      .await
      .tree(0)
      .map(|roles| roles.ids("").into_iter().collect())
      .unwrap_or_default()
}

fn key(id: u64) -> String {
   format!("{id:020}")
}

async fn text_that_comes_first(query: &str, key: String) -> Option<String> {
   let row = past::first(query, vec![key]).await;
   row.text(0).or_else(|| row.text(1))
}

#[cfg(test)]
mod tests {
   use super::*;

   fn person(global_name: Option<&str>, username: Option<&str>) -> Option<String> {
      let person = Person {
         id:          Some(1),
         global_name: global_name.map(str::to_owned),
         username:    username.map(str::to_owned),
         avatar:      None,
      };
      person.name()
   }

   #[test]
   fn the_shown_name_comes_first() {
      assert_eq!(person(Some("Ada"), Some("ada.l")).as_deref(), Some("Ada"));
      assert_eq!(person(Some("  "), Some("ada.l")).as_deref(), Some("ada.l"));
      assert_eq!(person(None, None), None);
   }

   #[test]
   fn a_server_name_is_asked_again_after_a_while() {
      let mut names = Fresh::new();
      assert_eq!(names.get(5, STALE * 9), None);
      names.kept.keep(5, "Chess club");
      assert_eq!(names.get(5, STALE * 10), Some("Chess club"));
      assert_eq!(names.get(5, STALE * 10 + 1), None);
   }
}
