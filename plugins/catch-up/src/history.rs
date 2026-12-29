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

pub async fn recent(plugin: &str, channel: u64, most: usize) -> Result<Vec<Tree>, Failure> {
   let mut found: Vec<Tree> = Vec::new();
   let mut before: Option<u64> = None;
   let mut retries = 0;
   while found.len() < most {
      let page = (most - found.len()).min(100);
      let path = match before {
         Some(anchor) => format!("/channels/{channel}/messages?limit={page}&before={anchor}"),
         None => format!("/channels/{channel}/messages?limit={page}"),
      };
      let response = match rest::get(path).await {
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
      if matches!(response.status, 401 | 403 | 404) {
         if found.is_empty() {
            return Err(Failure::NoAccess);
         }
         break;
      }
      if !(200..300).contains(&response.status) {
         app::warn(&format!("{plugin}: messages HTTP {}", response.status));
         if found.is_empty() {
            return Err(Failure::Offline);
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
      before = items.last().and_then(message_id);
      found.extend(items);
      if fetched < page || before.is_none() {
         break;
      }
      app::sleep(300).await;
   }
   Ok(found)
}
