use velacord_sdk::{
   ToJson,
   Tree,
   past,
};

use crate::copies;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
   Server(u64),
   Dm,
   Unknown,
}

impl Home {
   pub const fn server(self) -> Option<u64> {
      match self {
         Self::Server(id) => Some(id),
         Self::Dm | Self::Unknown => None,
      }
   }
}

async fn text_that_comes_first(query: &str, arg: String) -> Option<String> {
   past::rows(&query.to_owned(), vec![arg])
      .await
      .first()?
      .text(0)
}

pub async fn message(id: u64, channel: Option<u64>) -> Option<Tree> {
   let found = match channel {
      Some(channel) => {
         let query = "SELECT CAST(v AS TEXT) FROM messages WHERE k = ? LIMIT 1";
         text_that_comes_first(query, format!("{channel:020}:{id:020}")).await
      },
      None => {
         let query = "SELECT CAST(v AS TEXT) FROM messages WHERE k LIKE ? LIMIT 1";
         text_that_comes_first(query, format!("%:{id:020}")).await
      },
   };
   let found = found?;
   copies::about(&found).filter(|about| about.id == Some(id))?;
   Tree::parse(&found)
}

pub async fn home_of(channel: u64) -> Home {
   let query = "SELECT k FROM channels WHERE k LIKE ? LIMIT 1";
   let key = text_that_comes_first(query, format!("%:{channel:020}")).await;
   match key
      .as_deref()
      .and_then(|key| key.split(':').next()?.parse().ok())
   {
      Some(0) => Home::Dm,
      Some(server) => Home::Server(server),
      None => Home::Unknown,
   }
}

pub async fn nicknames(server: u64, people: &[u64]) -> Vec<(u64, String)> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.nick') FROM members \
                WHERE k IN (SELECT value FROM json_each(?))";
   let keys = people
      .iter()
      .map(|person| format!("{server:020}:{person:020}"))
      .collect::<Vec<_>>();
   let found = past::rows(query, vec![keys.to_json()]).await;
   let named = found
      .iter()
      .filter_map(|row| row.number(0).zip(row.text(1)));
   named.collect()
}

pub async fn roles(server: u64) -> Vec<(u64, String)> {
   let query = "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k = ? LIMIT 1";
   let Some(roles) = text_that_comes_first(query, format!("{server:020}"))
      .await
      .as_deref()
      .and_then(Tree::parse)
   else {
      return Vec::new();
   };
   let listed = roles.items();
   let roles = if listed.is_empty() {
      roles.entries().into_iter().map(|(_, role)| role).collect()
   } else {
      listed
   };
   roles
      .iter()
      .filter_map(|role| Some((role.id("id")?, role.text("name")?)))
      .collect()
}
