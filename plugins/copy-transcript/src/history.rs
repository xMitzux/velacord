use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   rest,
};

pub enum Failure {
   NoAccess,
   Offline,
}

impl Failure {
   pub const fn sentence(&self) -> &'static str {
      match self {
         Self::NoAccess => "Discord didn't let you read the messages here",
         Self::Offline => "Couldn't reach Discord. Try again in a moment",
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

pub fn author_name(message: &Tree) -> String {
   message
      .at("author")
      .and_then(|author| text_of(&author, "global_name").or_else(|| text_of(&author, "username")))
      .unwrap_or_else(|| "Someone".to_owned())
}

pub fn message_id(message: &Tree) -> Option<u64> {
   id_of(message.at("id"))
}

pub async fn after(
   plugin: &str,
   channel: u64,
   start: u64,
   most: usize,
) -> Result<Vec<Tree>, Failure> {
   let mut found: Vec<Tree> = Vec::new();
   let mut anchor = start;
   let mut retries = 0;
   while found.len() < most {
      let page = (most - found.len()).min(100);
      let response = match rest::get(format!(
         "/channels/{channel}/messages?limit={page}&after={anchor}"
      ))
      .await
      {
         Ok(response) => response,
         Err(err) => {
            app::warn(&format!("{plugin}: reading messages: {err:?}"));
            if found.is_empty() {
               return Err(Failure::Offline);
            }
            break;
         },
      };
      if response.status == 429 && retries < 3 {
         retries += 1;
         app::sleep(1500).await;
         continue;
      }
      if !(200..300).contains(&response.status) {
         app::warn(&format!("{plugin}: messages HTTP {}", response.status));
         if found.is_empty() {
            return Err(if matches!(response.status, 401 | 403 | 404) {
               Failure::NoAccess
            } else {
               Failure::Offline
            });
         }
         break;
      }
      let Some(list) = response
         .body
         .tree()
         .filter(|list| list.sort() == Kind::List)
      else {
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
      app::sleep(300).await;
   }
   found.sort_by_key(|message| message_id(message).unwrap_or(0));
   Ok(found)
}
