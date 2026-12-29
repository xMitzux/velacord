mod cache;
mod marks;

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
   lists::Which,
   marks::{
      Drawing,
      Place,
   },
};

const SPAMMER: u64 = 1 << 20;
const RED: u32 = 0xFFF2_3F43;
const LABEL: &str = "likely spammer";
const RESCAN_MS: u32 = 1_800_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Name,
   Messages,
   Members,
   Rescan,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "chat",
      title = "Mark in chat",
      about = "Show the mark next to their name on their messages",
      usual = true
   )]
   chat:  bool,
   #[option(
      key = "lists",
      title = "Mark in member and DM lists",
      about = "Show the mark in the member list and your DM list",
      usual = true
   )]
   lists: bool,
}

thread_local! {
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
}

fn bits(value: Option<Tree>) -> u64 {
   value
      .and_then(|value| {
         value.as_id().or_else(|| {
            value
               .as_whole()
               .and_then(|number| u64::try_from(number).ok())
         })
      })
      .unwrap_or(0)
}

fn cell_bits(text: Option<String>) -> u64 {
   text.and_then(|text| text.parse::<u64>().ok()).unwrap_or(0)
}

async fn scan_cache() {
   let rows = cache::rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.public_flags'), json_extract(CAST(v AS TEXT), '$.flags') FROM users \
       WHERE (CAST(json_extract(CAST(v AS TEXT), '$.public_flags') AS INTEGER) & 1048576) != 0 \
       OR (CAST(json_extract(CAST(v AS TEXT), '$.flags') AS INTEGER) & 1048576) != 0",
      Vec::new(),
   )
   .await;
   let me = app::me();
   let found = rows
      .iter()
      .filter_map(|row| {
         let user = cache::cell_text(row.first())?.parse::<u64>().ok()?;
         let flags =
            cell_bits(cache::cell_text(row.get(1))) | cell_bits(cache::cell_text(row.get(2)));
         (flags & SPAMMER != 0 && Some(user) != me).then(|| (user, LABEL.to_owned(), RED))
      })
      .collect::<Vec<_>>();
   marks::set_many(found);
}

fn start(options: &Options) {
   let lists = if options.lists {
      vec![Which::Members, Which::Chats]
   } else {
      Vec::new()
   };
   let chat = options.chat.then(|| Place::AuthorName.name());
   marks::start(Hook::Name.into(), chat, &lists);
}

struct SpammerMarks;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Marks people Discord itself has flagged as a likely spammer, in chat and in your lists, not only in message requests",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SpammerMarks {
   async fn start() -> Result<(), String> {
      start(&Options::load());
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Messages, Event::MessageCreate.name()),
         (Hook::Members, "GUILD_MEMBER_ADD"),
         (Hook::Members, Event::RelationshipAdd.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => app::note(&format!("spammer-marks: no {event} events: {}", err.name())),
         }
      }
      HOOKS.set(hooks);
      scan_cache().await;
      app::later(Hook::Rescan, 0);
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      marks::render(id)
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      let user = match tag {
         Hook::Messages => json.at("author"),
         _ => json.at("user"),
      };
      let Some(user) = user else {
         return;
      };
      let Some(id) = user.id("id") else {
         return;
      };
      if Some(id) == app::me() {
         return;
      }
      if (bits(user.at("public_flags")) | bits(user.at("flags"))) & SPAMMER != 0 {
         marks::set(id, LABEL, RED);
      }
   }

   async fn later(tag: Hook, _id: u64) {
      if tag != Hook::Rescan {
         return;
      }
      loop {
         app::sleep(RESCAN_MS).await;
         scan_cache().await;
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      marks::stop_lists();
      marks::stop_chat();
      start(&options);
   }
}
