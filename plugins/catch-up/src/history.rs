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
}

impl Failure {
   pub const fn sentence(&self) -> &'static str {
      match self {
         Self::NoAccess => "Discord didn't let you read the messages here",
         Self::Offline => "Couldn't reach Discord. Try again in a moment",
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
