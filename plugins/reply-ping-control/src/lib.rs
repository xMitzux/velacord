use velacord_sdk::{
   Hold,
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
};

velacord_sdk::options! {
   always_ping as "always_ping" = switch(off),
      "Always ping me on replies",
      "Get pinged whenever someone replies to you, even if they turned the ping off";

   allow_list as "allow_list" = people,
      "Always ping me for these people",
      "Replies from these people always ping you";

   block_list as "block_list" = people,
      "Never ping me for these people",
      "Replies from these people never ping you";
}

fn listed(list: &str, user: u64) -> bool {
   list
      .split([',', ' ', '\n'])
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .any(|id| id == user)
}

fn mentions_me(mentions: &[Tree], me: u64) -> bool {
   mentions.iter().any(|user| user.id("id") == Some(me))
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
   let Some(author) = message
      .at("author")
      .and_then(|author| author.at("id"))
      .and_then(|value| value.id(""))
   else {
      return;
   };
   if author == me {
      return;
   }
   let Some(replied) = message.at("referenced_message") else {
      return;
   };
   let replied_author = replied.at("author");
   if replied_author
      .as_ref()
      .and_then(|author| author.at("id"))
      .and_then(|value| value.id(""))
      != Some(me)
   {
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
            .filter(|user| user.id("id") != Some(me))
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
      events::listen_first(0u32, Event::MessageCreate, all).hold()?;
      Ok(())
   }

   fn passes(_tag: u32, payload: &Heard) -> bool {
      if let Some(me) = app::me() {
         adjust(payload, me);
      }
      true
   }
}
