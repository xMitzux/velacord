use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
      get,
   },
   discord_write::intercept_responses,
   entities::Body,
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
};
use velacord_sdk::Api;

const REPLY: u64 = 19;
const PLAIN_REFERENCE: u64 = 0;
const LOOKUPS_EACH_PAGE: usize = 8;
const REMEMBERED: usize = 2_000;

#[derive(Clone)]
enum Original {
   Here(String),
   Gone,
}

enum Asked {
   Answer(Original),
   Unsure,
   SlowDown,
}

thread_local! {
   static WATCH: RefCell<Option<Interceptor>> = const { RefCell::new(None) };
   static KNOWN: RefCell<HashMap<u64, Original>> = RefCell::new(HashMap::new());
}

fn unloaded_reply(message: &Value) -> Option<(u64, u64)> {
   let kind = message.get("type").and_then(|kind| kind.unsigned());
   if kind != Some(REPLY) || message.get("referenced_message").is_some() {
      return None;
   }
   let reference = message.get("message_reference")?;
   let reference_kind = reference
      .get("type")
      .and_then(|kind| kind.unsigned())
      .unwrap_or(PLAIN_REFERENCE);
   if reference_kind != PLAIN_REFERENCE {
      return None;
   }
   let target = reference.get("message_id")?.unsigned()?;
   let channel = reference
      .get("channel_id")
      .and_then(|channel| channel.unsigned())
      .or_else(|| message.get("channel_id")?.unsigned())?;
   Some((channel, target))
}

fn remember(target: u64, original: &Original) {
   KNOWN.with_borrow_mut(|known| {
      if known.len() >= REMEMBERED {
         known.clear();
      }
      known.insert(target, original.clone());
   });
}

async fn ask(channel: u64, target: u64) -> Asked {
   let path = format!("/channels/{channel}/messages?limit=1&around={target}");
   let response = match get(path).await {
      Ok(response) => response,
      Err(err) => {
         write(Level::Info, &format!("valid-reply: {err:?}"));
         return Asked::Unsure;
      },
   };
   if response.status == 429 {
      return Asked::SlowDown;
   }
   if response.status != 200 {
      return Asked::Unsure;
   }
   let Some(nearest) = Value::parse(&response.body).and_then(|list| list.items().into_iter().next())
   else {
      return Asked::Unsure;
   };
   let original = if nearest.get("id").and_then(|id| id.unsigned()) == Some(target) {
      Original::Here(nearest.to_text())
   } else {
      Original::Gone
   };
   remember(target, &original);
   Asked::Answer(original)
}

async fn originals(wanted: &[(u64, u64)]) -> HashMap<u64, Original> {
   let mut found = HashMap::new();
   let mut asked = 0;
   for &(channel, target) in wanted {
      if found.contains_key(&target) {
         continue;
      }
      if let Some(original) = KNOWN.with_borrow(|known| known.get(&target).cloned()) {
         found.insert(target, original);
         continue;
      }
      if asked >= LOOKUPS_EACH_PAGE {
         continue;
      }
      asked += 1;
      match ask(channel, target).await {
         Asked::Answer(original) => {
            found.insert(target, original);
         },
         Asked::Unsure => {},
         Asked::SlowDown => break,
      }
   }
   found
}

fn filled(message: &Value, found: &HashMap<u64, Original>) -> String {
   let original = unloaded_reply(message).and_then(|(_, target)| found.get(&target));
   let Some(original) = original else {
      return message.to_text();
   };
   let json = match original {
      Original::Here(json) => json.as_str(),
      Original::Gone => "null",
   };
   let _ = message.set("referenced_message", json);
   message.to_text()
}

struct ValidReply;

#[velacord_sdk::plugin(
   grants: [discord_write],
   description: "Loads the message a reply points to when Discord says it could not be loaded",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ValidReply {
   async fn init() -> Result<(), String> {
      WATCH.set(Some(intercept_responses(0, &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      })));
      Ok(())
   }

   async fn discord_rewrite_response(
      _tag: u32,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if status != 200 {
         return None;
      }
      let list = body.json()?;
      if list.kind() != Kind::Array {
         return None;
      }
      let messages = list.items();
      let wanted = messages.iter().filter_map(unloaded_reply).collect::<Vec<_>>();
      if wanted.is_empty() {
         return None;
      }
      let found = originals(&wanted).await;
      if found.is_empty() {
         return None;
      }
      let rebuilt = messages
         .iter()
         .map(|message| filled(message, &found))
         .collect::<Vec<_>>();
      Some(Response {
         status,
         body: format!("[{}]", rebuilt.join(",")),
      })
   }
}
