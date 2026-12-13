mod cache;
mod marks;

use std::cell::RefCell;

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      sleep,
   },
   json::Value,
   lists::SideList,
   log::{
      Level,
      write,
   },
   ui::Rendered,
};
use velacord_sdk::{
   Decoration,
   Event,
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "chat",
      title = "Mark in chat",
      description = "Show the mark next to their name on their messages",
      default = true
   )]
   chat:  bool,
   #[setting(
      key = "lists",
      title = "Mark in member and DM lists",
      description = "Show the mark in the member list and your DM list",
      default = true
   )]
   lists: bool,
}

thread_local! {
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
}

fn bits(value: Option<Value>) -> u64 {
   value.and_then(|value| value.unsigned().or_else(|| value.integer().and_then(|number| u64::try_from(number).ok()))).unwrap_or(0)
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
   let me = current_user();
   let found = rows
      .iter()
      .filter_map(|row| {
         let user = cache::cell_text(row.first())?.parse::<u64>().ok()?;
         let flags = cell_bits(cache::cell_text(row.get(1))) | cell_bits(cache::cell_text(row.get(2)));
         (flags & SPAMMER != 0 && Some(user) != me).then(|| (user, LABEL.to_owned(), RED))
      })
      .collect::<Vec<_>>();
   marks::set_many(found);
}

fn start(options: &Options) {
   let lists = if options.lists { vec![SideList::Members, SideList::DirectMessages] } else { Vec::new() };
   let chat = options.chat.then(|| Decoration::AuthorName.name());
   marks::start(Hook::Name.into(), chat, &lists);
}

struct SpammerMarks;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway],
   settings: Options,
   description: "Marks people Discord itself has flagged as a likely spammer, in chat and in your lists, not only in message requests",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SpammerMarks {
   async fn init() -> Result<(), String> {
      start(&Options::load());
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Messages, Event::MessageCreate.name()),
         (Hook::Members, "GUILD_MEMBER_ADD"),
         (Hook::Members, Event::RelationshipAdd.name()),
      ] {
         match subscribe(hook.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("spammer-marks: no {event} events: {}", err.name())),
         }
      }
      HOOKS.set(hooks);
      scan_cache().await;
      defer(Hook::Rescan.into(), 0);
      Ok(())
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      marks::render(id)
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      let user = match tag {
         Hook::Messages => json.get("author"),
         _ => json.get("user"),
      };
      let Some(user) = user else {
         return;
      };
      let Some(id) = user.get("id").and_then(|id| id.unsigned()) else {
         return;
      };
      if Some(id) == current_user() {
         return;
      }
      if (bits(user.get("public_flags")) | bits(user.get("flags"))) & SPAMMER != 0 {
         marks::set(id, LABEL, RED);
      }
   }

   async fn deferred(tag: Hook, _id: u64) {
      if tag != Hook::Rescan {
         return;
      }
      loop {
         sleep(RESCAN_MS).await;
         scan_cache().await;
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      marks::stop_lists();
      marks::stop_chat();
      start(&options);
   }
}
