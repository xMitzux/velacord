mod fold;
mod marks;

use velacord_sdk::{
   app,
   events,
   events::{
      Event,
      Heard,
   },
   lists::Which,
   marks::{
      Drawing,
      Place,
   },
   past,
};

const AMBER: u32 = 0xFFF0_A020;
const RED: u32 = 0xFFF2_3F43;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Name,
   Messages,
   Members,
}

velacord_sdk::options! {
   hidden = switch(on),
      "Hidden and reversed characters",
      "Mark names with invisible characters or characters that flip the text direction";

   mixed = switch(on),
      "Mixed alphabets",
      "Mark names that slip Cyrillic or Greek letters into a Latin word, like a Cyrillic a in Pаypal";

   lists = switch(on),
      "Also in member and DM lists",
      "Show the mark in the member list and your DM list, not only in chat";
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
   if Some(user) == app::me() {
      return None;
   }
   names
      .iter()
      .flatten()
      .find_map(|name| verdict(name, options))
      .map(|(text, color)| (user, text.to_owned(), color))
}

async fn scan_cache(options: &Options) {
   let users = past::rows("SELECT k, json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username') FROM users", Vec::new())
   .await;
   let mut found = users
      .iter()
      .filter_map(|row| {
         let user = row.number::<u64>(0)?;
         judge(user, &[row.text(1), row.text(2)], options)
      })
      .collect::<Vec<_>>();
   let nicks = past::rows(
      "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.nick') FROM members \
       WHERE json_extract(CAST(v AS TEXT), '$.nick') IS NOT NULL",
      Vec::new(),
   )
   .await;
   found.extend(nicks.iter().filter_map(|row| {
      let user = row.number::<u64>(0)?;
      judge(user, &[row.text(1)], options)
   }));
   marks::set_many(found);
}

fn lists(on: bool) -> Vec<Which> {
   if on {
      vec![Which::Members, Which::Chats]
   } else {
      Vec::new()
   }
}

struct SneakyNames;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Marks people whose name hides invisible characters, flips the text direction or mixes alphabets to look like someone else",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SneakyNames {
   async fn start() -> Result<(), String> {
      let options = Options::load();
      marks::start(
         Hook::Name.into(),
         Some(Place::AuthorName.name()),
         &lists(options.lists),
      );
      events::watch([
         (Hook::Messages, Event::MessageCreate.name()),
         (Hook::Members, "GUILD_MEMBER_ADD"),
         (Hook::Members, Event::GuildMemberUpdate.name()),
      ]);
      scan_cache(&options).await;
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      marks::render(id)
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      let (user, nick) = match tag {
         Hook::Messages => (json.at("author"), json.word("member/nick")),
         _ => (json.at("user"), json.word("nick")),
      };
      let Some(user) = user else {
         return;
      };
      let Some(id) = user.id("id") else {
         return;
      };
      if marks::has(id) {
         return;
      }
      let options = Options::load();
      if let Some((user, text, color)) = judge(
         id,
         &[user.word("global_name"), user.word("username"), nick],
         &options,
      ) {
         marks::set(user, &text, color);
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      marks::stop_lists();
      marks::clear();
      marks::start(
         Hook::Name.into(),
         Some(Place::AuthorName.name()),
         &lists(options.lists),
      );
      scan_cache(&options).await;
   }
}
