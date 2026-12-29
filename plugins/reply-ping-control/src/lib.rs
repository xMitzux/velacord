use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
};

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "always_ping",
      title = "Always ping me on replies",
      about = "Get pinged whenever someone replies to you, even if they turned the ping off",
      usual = false
   )]
   always_ping: bool,
   #[option(
      key = "allow_list",
      title = "Always ping me for these people",
      about = "Replies from these people always ping you",
      usual = "",
      ids = "people"
   )]
   allow_list:  String,
   #[option(
      key = "block_list",
      title = "Never ping me for these people",
      about = "Replies from these people never ping you",
      usual = "",
      ids = "people"
   )]
   block_list:  String,
}

thread_local! {
   static HOOK: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

fn listed(list: &str, user: u64) -> bool {
   list
      .split([',', ' ', '\n'])
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .any(|id| id == user)
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   value?.as_id()
}

fn mentions_me(mentions: &[Tree], me: u64) -> bool {
   mentions.iter().any(|user| id_of(user.at("id")) == Some(me))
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

fn adjust(message: &Tree, me: u64) {
   let Some(author) = id_of(message.at("author").and_then(|author| author.at("id"))) else {
      return;
   };
   if author == me {
      return;
   }
   let Some(replied) = message.at("referenced_message") else {
      return;
   };
   let replied_author = replied.at("author");
   if id_of(replied_author.as_ref().and_then(|author| author.at("id"))) != Some(me) {
      return;
   }
   let mentions = message.list("mentions");
   let pinged = mentions_me(&mentions, me);
   let content = message.text("content").unwrap_or_default();
   let written = content.contains(&format!("<@{me}>")) || content.contains(&format!("<@!{me}>"));
   match wish(&Options::load(), author) {
      Wish::Quiet if pinged && !written => {
         let kept = mentions
            .iter()
            .filter(|user| id_of(user.at("id")) != Some(me))
            .map(|it| it.json(false))
            .collect::<Vec<_>>();
         message.change("mentions", &format!("[{}]", kept.join(",")));
      },
      Wish::Ping if !pinged => {
         let Some(me_json) = replied_author.map(|author| author.json(false)) else {
            return;
         };
         let mut all = mentions.iter().map(|it| it.json(false)).collect::<Vec<_>>();
         all.push(me_json);
         message.change("mentions", &format!("[{}]", all.join(",")));
      },
      _ => {},
   }
}

struct ReplyPingControl;

#[velacord_sdk::plugin(
   options: Options,
   description: "Replies stop pinging you, except from people you pick or when you turn on pings for every reply",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReplyPingControl {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hook = events::listen_first(0u32, Event::MessageCreate, all)?;
      HOOK.set(Some(hook));
      Ok(())
   }

   fn passes(_tag: u32, payload: &Heard) -> bool {
      if let Some(me) = app::me() {
         adjust(payload, me);
      }
      true
   }
}
