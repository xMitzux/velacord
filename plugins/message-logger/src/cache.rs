use velacord_sdk::{
   Tree,
   app,
   past::{
      self,
      Cell,
   },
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

pub fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Nothing | Cell::Whole(_) | Cell::Number(_) => None,
   }
   .filter(|text| !text.is_empty())
}

pub async fn rows(query: String, args: Vec<String>) -> Vec<Vec<Cell>> {
   match past::ask(query, args).await {
      Ok(found) => found.rows,
      Err(err) => {
         app::warn(&format!("asking Discord's cache: {err}"));
         Vec::new()
      },
   }
}

async fn first_text(query: &str, arg: String) -> Option<String> {
   cell_text(rows(query.to_owned(), vec![arg]).await.first()?.first())
}

pub async fn message(id: u64, channel: Option<u64>) -> Option<Tree> {
   let found = match channel {
      Some(channel) => {
         let query = "SELECT CAST(v AS TEXT) FROM messages WHERE k = ? LIMIT 1";
         first_text(query, format!("{channel:020}:{id:020}")).await
      },
      None => {
         let query = "SELECT CAST(v AS TEXT) FROM messages WHERE k LIKE ? LIMIT 1";
         first_text(query, format!("%:{id:020}")).await
      },
   };
   let found = found?;
   copies::about(&found).filter(|about| about.id == Some(id))?;
   Tree::parse(&found)
}

pub async fn home_of(channel: u64) -> Home {
   let query = "SELECT k FROM channels WHERE k LIKE ? LIMIT 1";
   let key = first_text(query, format!("%:{channel:020}")).await;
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
   if people.is_empty() {
      return Vec::new();
   }
   let marks = vec!["?"; people.len()].join(",");
   let query = format!(
      "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.nick') FROM members WHERE k IN ({marks})"
   );
   let keys = people
      .iter()
      .map(|person| format!("{server:020}:{person:020}"))
      .collect();
   rows(query, keys)
      .await
      .iter()
      .filter_map(|row| {
         Some((
            cell_text(row.first())?.parse().ok()?,
            cell_text(row.get(1))?,
         ))
      })
      .collect()
}

pub async fn roles(server: u64) -> Vec<(u64, String)> {
   let query = "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k = ? LIMIT 1";
   let Some(roles) = first_text(query, format!("{server:020}"))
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
