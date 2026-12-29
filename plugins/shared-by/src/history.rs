use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   rest,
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
         Self::Indexing => {
            "Discord is still preparing search for this place. Try again in a minute"
         },
      }
   }
}

pub fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value
      .as_id()
      .or_else(|| value.as_text().and_then(|text| text.parse().ok()))
}

pub fn text_of(value: &Tree, key: &str) -> Option<String> {
   value.field(key)?.as_text().filter(|text| !text.is_empty())
}

pub fn author_id(message: &Tree) -> Option<u64> {
   id_of(message.at("author")?.at("id"))
}

pub fn author_name(message: &Tree) -> String {
   message
      .at("author")
      .and_then(|author| text_of(&author, "global_name").or_else(|| text_of(&author, "username")))
      .unwrap_or_else(|| "Someone".to_owned())
}

pub fn message_id(message: &Tree) -> Option<u64> {
   id_of(message.at("id"))
}

pub async fn search(
   plugin: &str,
   guild: Option<u64>,
   channel: u64,
   query: &str,
   pages: usize,
) -> Result<Vec<Tree>, Failure> {
   let base = match guild {
      Some(guild) => format!("/guilds/{guild}/messages/search?"),
      None => format!("/channels/{channel}/messages/search?"),
   };
   let mut found: Vec<Tree> = Vec::new();
   let mut page = 0;
   let mut retries = 0;
   while page < pages {
      let response = match rest::get(format!("{base}{query}&offset={}", page * 25)).await {
         Ok(response) => response,
         Err(err) => {
            app::warn(&format!("{plugin}: search: {err:?}"));
            if found.is_empty() {
               return Err(Failure::Offline);
            }
            break;
         },
      };
      if (response.status == 202 || response.status == 429) && retries < 3 {
         retries += 1;
         app::sleep(2000).await;
         continue;
      }
      if response.status == 202 {
         return if found.is_empty() {
            Err(Failure::Indexing)
         } else {
            Ok(found)
         };
      }
      if !(200..300).contains(&response.status) {
         app::warn(&format!("{plugin}: search HTTP {}", response.status));
         if found.is_empty() {
            return Err(if matches!(response.status, 401 | 403 | 404) {
               Failure::NoAccess
            } else {
               Failure::Offline
            });
         }
         break;
      }
      let Some(body) = response.body.tree() else {
         break;
      };
      let total = body.id("total_results").unwrap_or(0);
      let groups = body.list("messages");
      if groups.is_empty() {
         break;
      }
      for group in groups {
         let hit = if group.sort() == Kind::List {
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
      app::sleep(1000).await;
   }
   Ok(found)
}
