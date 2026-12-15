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
