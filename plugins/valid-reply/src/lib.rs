use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
};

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
   static WATCH: RefCell<Option<rest::Watch>> = const { RefCell::new(None) };
   static KNOWN: RefCell<HashMap<u64, Original>> = RefCell::new(HashMap::new());
}

fn unloaded_reply(message: &Tree) -> Option<(u64, u64)> {
   let kind = message.id("type");
   if kind != Some(REPLY) || message.at("referenced_message").is_some() {
      return None;
   }
   let reference = message.at("message_reference")?;
   let reference_kind = reference.id("type").unwrap_or(PLAIN_REFERENCE);
   if reference_kind != PLAIN_REFERENCE {
      return None;
   }
   let target = reference.id("message_id")?;
   let channel = reference
      .id("channel_id")
      .or_else(|| message.id("channel_id"))?;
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
   let response = match rest::get(path).await {
      Ok(response) => response,
      Err(err) => {
         app::note(&format!("valid-reply: {err:?}"));
         return Asked::Unsure;
      },
   };
   if response.status == 429 {
      return Asked::SlowDown;
   }
   if response.status != 200 {
      return Asked::Unsure;
   }
   let Some(nearest) = response
      .body
      .tree()
      .and_then(|list| list.items().into_iter().next())
   else {
      return Asked::Unsure;
   };
   let original = if nearest.id("id") == Some(target) {
      Original::Here(nearest.json(false))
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

fn filled(message: &Tree, found: &HashMap<u64, Original>) -> String {
   let original = unloaded_reply(message).and_then(|(_, target)| found.get(&target));
   let Some(original) = original else {
      return message.json(false);
   };
   let json = match original {
      Original::Here(json) => json.as_str(),
      Original::Gone => "null",
   };
   let _ = message.change("referenced_message", json);
   message.json(false)
}

struct ValidReply;

#[velacord_sdk::plugin(
   description: "Loads the message a reply points to when Discord says it could not be loaded",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ValidReply {
   async fn start() -> Result<(), String> {
      WATCH.set(Some(rest::hold_answers(
         0u32,
         &Route::to(Endpoint::Messages).only(Method::Get),
      )));
      Ok(())
   }

   async fn held(_tag: u32, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if status != 200 {
         return None;
      }
      let list = body.at("")?;
      if list.sort() != Kind::List {
         return None;
      }
      let messages = list.items();
      let wanted = messages
         .iter()
         .filter_map(unloaded_reply)
         .collect::<Vec<_>>();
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
      Some((status, format!("[{}]", rebuilt.join(","))))
   }
}
