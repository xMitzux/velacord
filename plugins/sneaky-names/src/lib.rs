mod cache;
mod fold;
mod marks;

use std::cell::RefCell;

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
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

const AMBER: u32 = 0xFFF0_A020;
const RED: u32 = 0xFFF2_3F43;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Name,
   Messages,
   Members,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "hidden",
      title = "Hidden and reversed characters",
      description = "Mark names with invisible characters or characters that flip the text direction",
      default = true
   )]
   hidden: bool,
   #[setting(
      key = "mixed",
      title = "Mixed alphabets",
      description = "Mark names that slip Cyrillic or Greek letters into a Latin word, like a Cyrillic a in Pаypal",
      default = true
   )]
   mixed:  bool,
   #[setting(
      key = "lists",
      title = "Also in member and DM lists",
      description = "Show the mark in the member list and your DM list, not only in chat",
      default = true
   )]
   lists:  bool,
}

thread_local! {
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
}

fn verdict(name: &str, options: &Options) -> Option<(&'static str, u32)> {
   if options.hidden && name.chars().any(fold::reverses) {
      return Some(("reversed text", RED));
   }
   if options.hidden && name.chars().any(fold::invisible) {
      return Some(("hidden characters", AMBER));
   }
   if options.mixed && fold::mixed_word(name) {
      return Some(("mixed letters", AMBER));
   }
   None
}

fn judge(user: u64, names: &[Option<String>], options: &Options) -> Option<(u64, String, u32)> {
   if Some(user) == current_user() {
      return None;
   }
   names
      .iter()
      .flatten()
      .find_map(|name| verdict(name, options))
      .map(|(text, color)| (user, text.to_owned(), color))
}

fn raw(json: &Value, key: &str) -> Option<String> {
   json.get(key)?.text().filter(|text| !text.is_empty())
}

async fn scan_cache(options: &Options) {
   let users = cache::rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username') FROM users",
      Vec::new(),
   )
   .await;
   let mut found = users
      .iter()
      .filter_map(|row| {
         let user = cache::cell_text(row.first())?.parse::<u64>().ok()?;
         judge(user, &[cache::cell_text(row.get(1)), cache::cell_text(row.get(2))], options)
      })
      .collect::<Vec<_>>();
   let nicks = cache::rows(
      "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.nick') FROM members \
       WHERE json_extract(CAST(v AS TEXT), '$.nick') IS NOT NULL",
      Vec::new(),
   )
   .await;
   found.extend(nicks.iter().filter_map(|row| {
      let user = cache::cell_text(row.first())?.parse::<u64>().ok()?;
      judge(user, &[cache::cell_text(row.get(1))], options)
   }));
   marks::set_many(found);
}

fn lists(on: bool) -> Vec<SideList> {
   if on { vec![SideList::Members, SideList::DirectMessages] } else { Vec::new() }
}

struct SneakyNames;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway],
   settings: Options,
   description: "Marks people whose name hides invisible characters, flips the text direction or mixes alphabets to look like someone else",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SneakyNames {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      marks::start(Hook::Name.into(), Some(Decoration::AuthorName.name()), &lists(options.lists));
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Messages, Event::MessageCreate.name()),
         (Hook::Members, "GUILD_MEMBER_ADD"),
         (Hook::Members, Event::GuildMemberUpdate.name()),
      ] {
         match subscribe(hook.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("sneaky-names: no {event} events: {}", err.name())),
         }
      }
      HOOKS.set(hooks);
      scan_cache(&options).await;
      Ok(())
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      marks::render(id)
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      let (user, nick) = match tag {
         Hook::Messages => (json.get("author"), json.get("member").and_then(|member| raw(&member, "nick"))),
         _ => (json.get("user"), raw(&json, "nick")),
      };
      let Some(user) = user else {
         return;
      };
      let Some(id) = user.get("id").and_then(|id| id.unsigned()) else {
         return;
      };
      if marks::has(id) {
         return;
      }
      let options = Options::load();
      if let Some((user, text, color)) = judge(id, &[raw(&user, "global_name"), raw(&user, "username"), nick], &options) {
         marks::set(user, &text, color);
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      marks::stop_lists();
      marks::clear();
      marks::start(Hook::Name.into(), Some(Decoration::AuthorName.name()), &lists(options.lists));
      scan_cache(&options).await;
   }
}
