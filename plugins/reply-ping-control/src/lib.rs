use std::cell::RefCell;

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::current_user,
   json::Value,
   rewrite::intercept,
};
use velacord_sdk::Event;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "always_ping",
      title = "Always ping me on replies",
      description = "Get pinged whenever someone replies to you, even if they turned the ping off",
      default = false
   )]
   always_ping: bool,
   #[setting(
      key = "allow_list",
      title = "Always ping me for these people",
      description = "Replies from these people always ping you",
      default = "",
      ids = "users"
   )]
   allow_list:  String,
   #[setting(
      key = "block_list",
      title = "Never ping me for these people",
      description = "Replies from these people never ping you",
      default = "",
      ids = "users"
   )]
   block_list:  String,
}

thread_local! {
   static HOOK: RefCell<Option<Subscription>> = const { RefCell::new(None) };
}

fn listed(list: &str, user: u64) -> bool {
   list
      .split([',', ' ', '\n'])
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .any(|id| id == user)
}

fn id_of(value: Option<Value>) -> Option<u64> {
   value?.unsigned()
}

fn mentions_me(mentions: &[Value], me: u64) -> bool {
   mentions
      .iter()
      .any(|user| id_of(user.get("id")) == Some(me))
}

enum Wish {
   Ping,
   Quiet,
}

fn wish(options: &Options, author: u64) -> Wish {
   if listed(&options.block_list, author) {
      return Wish::Quiet;
   }
   if options.always_ping || listed(&options.allow_list, author) {
      return Wish::Ping;
   }
   Wish::Quiet
}

fn adjust(message: &Value, me: u64) {
   let Some(author) = id_of(message.get("author").and_then(|author| author.get("id"))) else {
      return;
   };
   if author == me {
      return;
   }
   let Some(replied) = message.get("referenced_message") else {
      return;
   };
   let replied_author = replied.get("author");
   if id_of(replied_author.as_ref().and_then(|author| author.get("id"))) != Some(me) {
      return;
   }
   let mentions = message
      .get("mentions")
      .map(|list| list.items())
      .unwrap_or_default();
   let pinged = mentions_me(&mentions, me);
   let content = message
      .get("content")
      .and_then(|content| content.text())
      .unwrap_or_default();
   let written = content.contains(&format!("<@{me}>")) || content.contains(&format!("<@!{me}>"));
   match wish(&Options::load(), author) {
      Wish::Quiet if pinged && !written => {
         let kept = mentions
            .iter()
            .filter(|user| id_of(user.get("id")) != Some(me))
            .map(Value::to_text)
            .collect::<Vec<_>>();
         message.set("mentions", &format!("[{}]", kept.join(",")));
      },
      Wish::Ping if !pinged => {
         let Some(me_json) = replied_author.map(|author| author.to_text()) else {
            return;
         };
         let mut all = mentions.iter().map(Value::to_text).collect::<Vec<_>>();
         all.push(me_json);
         message.set("mentions", &format!("[{}]", all.join(",")));
      },
      _ => {},
   }
}

struct ReplyPingControl;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [rewrite],
   description: "Replies stop pinging you, except from people you pick or when you turn on pings for every reply",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReplyPingControl {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hook = intercept(0, Event::MessageCreate.name(), all)?;
      HOOK.set(Some(hook));
      Ok(())
   }

   fn rewrite(_tag: u32, payload: &Payload) -> Verdict {
      if let Some(me) = current_user() {
         adjust(&payload.json(), me);
      }
      Verdict::Keep
   }
}
