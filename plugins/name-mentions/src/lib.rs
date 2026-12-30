use std::collections::HashMap;

use velacord_sdk::{
   Hold,
   Tree,
   Trouble,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks::{
      Drawing,
      Notes,
      Place,
   },
   past,
};

const PLUGIN: &str = "name-mentions";
const HEADER: u32 = 1;
const BODY: u32 = 2;
const CREATED: u32 = 3;
const LOOKUP: u32 = 4;
const LOAD_NAMES: u32 = 5;
const GOLD: u32 = 0xF0B232;
const SHORTEST_NAME: usize = 3;

velacord_sdk::options! {
   extra = lines,
      "Other names you go by",
      "Nicknames or short forms people use for you, one per line. Your username, display name and server nicknames are included already";

   tint = switch(on),
      "Color the message text too",
      "Gives those messages a light gold shade";

   bots = switch(off),
      "Include bots",
      "Also mark messages from bots that say your name";
}

#[derive(Default)]
struct State {
   marked: Notes<()>,
   global: Vec<String>,
   nicks:  HashMap<u64, String>,
   extra:  Vec<String>,
   tint:   bool,
   bots:   bool,
}

velacord_sdk::memory! {
   STATE: State;
}

fn usable(name: &str) -> Option<String> {
   let name = name.trim().to_lowercase();
   (name
      .chars()
      .filter(|letter| letter.is_alphanumeric())
      .count()
      >= SHORTEST_NAME)
      .then_some(name)
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.extra = options.extra.lines().filter_map(usable).collect();
      state.tint = options.tint;
      state.bots = options.bots;
      state.marked.start_over();
   });
}

async fn load_names() {
   let mut me = app::me();
   for _ in 0..90 {
      if me.is_some() {
         break;
      }
      app::sleep(2000).await;
      me = app::me();
   }
   let Some(me) = me else {
      app::note(&format!("{PLUGIN}: no account yet"));
      return;
   };
   let rows = past::rows(
      "SELECT CAST(v AS TEXT) FROM meta WHERE k = 'me' LIMIT 1",
      Vec::new(),
   )
   .await;
   let profile = rows
      .first()
      .and_then(|row| row.text(0))
      .and_then(|text| Tree::parse(&text));
   let mut global = Vec::new();
   for key in ["username", "global_name"] {
      if let Some(name) = profile
         .as_ref()
         .and_then(|me| me.text(key))
         .and_then(|name| usable(&name))
         && !global.contains(&name)
      {
         global.push(name);
      }
   }
   let nick_rows = past::rows("SELECT substr(k, 1, 20), json_extract(CAST(v AS TEXT), '$.nick') FROM members WHERE k LIKE ?", vec![format!("%:{me:020}")])
   .await;
   let nicks = nick_rows
      .iter()
      .filter_map(|row| {
         let guild = row.number(0)?;
         Some((guild, usable(&row.text(1)?)?))
      })
      .collect();
   STATE.with_borrow_mut(|state| {
      state.global = global;
      state.nicks = nicks;
      state.marked.start_over();
   });
}

fn has_word(haystack: &str, needle: &str) -> bool {
   let mut from = 0;
   while let Some(found) = haystack[from..].find(needle) {
      let start = from + found;
      let end = start + needle.len();
      let before = haystack[..start].chars().next_back();
      let after = haystack[end..].chars().next();
      let bounded = |letter: Option<char>| {
         letter.is_none_or(|letter| !letter.is_alphanumeric() && letter != '_')
      };
      if bounded(before) && bounded(after) {
         return true;
      }
      from = start + needle.len().max(1);
      while from < haystack.len() && !haystack.is_char_boundary(from) {
         from += 1;
      }
      if from >= haystack.len() {
         break;
      }
   }
   false
}

fn says_my_name(message: &Tree) -> bool {
   let Some(me) = app::me() else {
      return false;
   };
   let author = message.at("author");
   if author.as_ref().and_then(|author| author.id("id")) == Some(me) {
      return false;
   }
   let bot = author
      .as_ref()
      .and_then(|author| author.at("bot"))
      .and_then(|bot| bot.as_truth())
      .unwrap_or(false);
   let pinged = message
      .list("mentions")
      .iter()
      .any(|user| user.id("id") == Some(me));
   let everyone = message.truth("mention_everyone").unwrap_or(false);
   if pinged || everyone {
      return false;
   }
   let content = message.text("content").unwrap_or_default();
   if content.is_empty() {
      return false;
   }
   let text = content
      .split_whitespace()
      .filter(|word| !word.contains("://") && !word.starts_with("<@"))
      .collect::<Vec<_>>()
      .join(" ")
      .to_lowercase();
   let guild = message.guild();
   STATE.with_borrow(|state| {
      if bot && !state.bots {
         return false;
      }
      let nick = guild.and_then(|guild| state.nicks.get(&guild));
      state
         .global
         .iter()
         .chain(nick)
         .chain(state.extra.iter())
         .any(|name| has_word(&text, name))
   })
}

fn note(id: u64, marked: bool) {
   STATE.with_borrow_mut(|state| state.marked.set(id, marked.then_some(())));
}

struct NameMentions;

#[velacord_sdk::plugin(
   options: Options,
   description: "Marks messages that say your name without pinging you, so you notice when people talk about you",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NameMentions {
   async fn start() -> Result<(), String> {
      STATE.with_borrow_mut(|state| {
         state.marked.draws_at(HEADER, Place::MessageHeader, 3)?;
         if let Err(err) = state.marked.draws_at(BODY, Place::MessageText, 0) {
            app::note(&format!("the text stays without its color: {}", err.name()));
         }
         Ok::<_, Trouble>(())
      })?;
      let all = Only::ALL;
      events::listen(CREATED, Event::MessageCreate, all).offer("no new messages");
      apply(&Options::load());
      app::later(LOAD_NAMES, 0);
      Ok(())
   }

   fn draw(tag: u32, id: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         let nameless = state.global.is_empty() && state.extra.is_empty();
         if nameless || state.marked.of(id, LOOKUP).is_none() {
            return None;
         }
         if tag == HEADER {
            return Some(Drawing::words("said your name", 0xFF00_0000 | GOLD));
         }
         state.tint.then(|| Drawing::wash(0x5500_0000 | GOLD))
      })
   }

   async fn later(tag: u32, id: u64) {
      if tag == LOAD_NAMES {
         return load_names().await;
      }
      let message = past::message(id).await;
      note(id, message.as_ref().is_some_and(says_my_name));
   }

   async fn heard(_tag: u32, message: &Heard) {
      if let Some(id) = message.id("id") {
         note(id, says_my_name(message));
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
