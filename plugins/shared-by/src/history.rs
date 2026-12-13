#![allow(dead_code)]

use crate::velacord::plugin::{
   discord::get,
   host::sleep,
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
};

pub enum Failure {
   NoAccess,
   Offline,
   Indexing,
}

impl Failure {
   pub const fn sentence(&self) -> &'static str {
      match self {
         Self::NoAccess => "Discord didn't let you read the messages here",
         Self::Offline => "Couldn't reach Discord. Try again in a moment",
         Self::Indexing => "Discord is still preparing search for this place. Try again in a minute",
      }
   }
}

pub fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value
      .unsigned()
      .or_else(|| value.text().and_then(|text| text.parse().ok()))
}

pub fn text_of(value: &Value, key: &str) -> Option<String> {
   value.get(key)?.text().filter(|text| !text.is_empty())
}

pub fn author_id(message: &Value) -> Option<u64> {
   id_of(message.get("author")?.get("id"))
}

pub fn author_name(message: &Value) -> String {
   message
      .get("author")
      .and_then(|author| text_of(&author, "global_name").or_else(|| text_of(&author, "username")))
      .unwrap_or_else(|| "Someone".to_owned())
}

pub fn message_id(message: &Value) -> Option<u64> {
   id_of(message.get("id"))
}

pub async fn recent(plugin: &str, channel: u64, most: usize) -> Result<Vec<Value>, Failure> {
   let mut found: Vec<Value> = Vec::new();
   let mut before: Option<u64> = None;
   let mut retries = 0;
   while found.len() < most {
      let page = (most - found.len()).min(100);
      let path = match before {
         Some(anchor) => format!("/channels/{channel}/messages?limit={page}&before={anchor}"),
         None => format!("/channels/{channel}/messages?limit={page}"),
      };
      let response = match get(path).await {
         Ok(response) => response,
         Err(err) => {
            write(Level::Warn, &format!("{plugin}: reading messages: {err:?}"));
            if found.is_empty() {
               return Err(Failure::Offline);
            }
            break;
         },
      };
      if response.status == 429 && retries < 3 {
         retries += 1;
         sleep(1500).await;
         continue;
      }
      if matches!(response.status, 401 | 403 | 404) {
         if found.is_empty() {
            return Err(Failure::NoAccess);
         }
         break;
      }
      if !(200..300).contains(&response.status) {
         write(Level::Warn, &format!("{plugin}: messages HTTP {}", response.status));
         if found.is_empty() {
            return Err(Failure::Offline);
         }
         break;
      }
      let Some(list) = Value::parse(&response.body).filter(|list| list.kind() == Kind::Array) else {
         break;
      };
      let items = list.items();
      let fetched = items.len();
      before = items.last().and_then(message_id);
      found.extend(items);
      if fetched < page || before.is_none() {
         break;
      }
      sleep(300).await;
   }
   Ok(found)
}

pub async fn after(plugin: &str, channel: u64, start: u64, most: usize) -> Result<Vec<Value>, Failure> {
   let mut found: Vec<Value> = Vec::new();
   let mut anchor = start;
   let mut retries = 0;
   while found.len() < most {
      let page = (most - found.len()).min(100);
      let response = match get(format!("/channels/{channel}/messages?limit={page}&after={anchor}")).await {
         Ok(response) => response,
         Err(err) => {
            write(Level::Warn, &format!("{plugin}: reading messages: {err:?}"));
            if found.is_empty() {
               return Err(Failure::Offline);
            }
            break;
         },
      };
      if response.status == 429 && retries < 3 {
         retries += 1;
         sleep(1500).await;
         continue;
      }
      if !(200..300).contains(&response.status) {
         write(Level::Warn, &format!("{plugin}: messages HTTP {}", response.status));
         if found.is_empty() {
            return Err(if matches!(response.status, 401 | 403 | 404) {
               Failure::NoAccess
            } else {
               Failure::Offline
            });
         }
         break;
      }
      let Some(list) = Value::parse(&response.body).filter(|list| list.kind() == Kind::Array) else {
         break;
      };
      let items = list.items();
      let fetched = items.len();
      let newest = items.iter().filter_map(message_id).max();
      found.extend(items);
      match newest {
         Some(newest) if fetched >= page => anchor = newest,
         _ => break,
      }
      sleep(300).await;
   }
   found.sort_by_key(|message| message_id(message).unwrap_or(0));
   Ok(found)
}

pub async fn search(
   plugin: &str,
   guild: Option<u64>,
   channel: u64,
   query: &str,
   pages: usize,
) -> Result<Vec<Value>, Failure> {
   let base = match guild {
      Some(guild) => format!("/guilds/{guild}/messages/search?"),
      None => format!("/channels/{channel}/messages/search?"),
   };
   let mut found: Vec<Value> = Vec::new();
   let mut page = 0;
   let mut retries = 0;
   while page < pages {
      let response = match get(format!("{base}{query}&offset={}", page * 25)).await {
         Ok(response) => response,
         Err(err) => {
            write(Level::Warn, &format!("{plugin}: search: {err:?}"));
            if found.is_empty() {
               return Err(Failure::Offline);
            }
            break;
         },
      };
      if (response.status == 202 || response.status == 429) && retries < 3 {
         retries += 1;
         sleep(2000).await;
         continue;
      }
      if response.status == 202 {
         return if found.is_empty() { Err(Failure::Indexing) } else { Ok(found) };
      }
      if !(200..300).contains(&response.status) {
         write(Level::Warn, &format!("{plugin}: search HTTP {}", response.status));
         if found.is_empty() {
            return Err(if matches!(response.status, 401 | 403 | 404) {
               Failure::NoAccess
            } else {
               Failure::Offline
            });
         }
         break;
      }
      let Some(body) = Value::parse(&response.body) else {
         break;
      };
      let total = body.get("total_results").and_then(|total| total.unsigned()).unwrap_or(0);
      let groups = body.get("messages").map(|groups| groups.items()).unwrap_or_default();
      if groups.is_empty() {
         break;
      }
      for group in groups {
         let hit = if group.kind() == Kind::Array {
            group.items().into_iter().next()
         } else {
            Some(group)
         };
         if let Some(hit) = hit {
            found.push(hit);
         }
      }
      page += 1;
      if (page * 25) as u64 >= total {
         break;
      }
      sleep(1000).await;
   }
   Ok(found)
}
