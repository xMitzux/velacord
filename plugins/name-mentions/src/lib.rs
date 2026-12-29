mod names;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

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
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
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
const KEPT: usize = 8192;
const GOLD: u32 = 0xF0B232;
const SHORTEST_NAME: usize = 3;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "extra",
      title = "Other names you go by",
      about = "Nicknames or short forms people use for you, one per line. Your username, display name and server nicknames are included already",
      usual = "",
      lines
   )]
   extra: String,
   #[option(
      key = "tint",
      title = "Color the message text too",
      about = "Gives those messages a light gold shade",
      usual = true
   )]
   tint:  bool,
   #[option(
      key = "bots",
      title = "Include bots",
      about = "Also mark messages from bots that say your name",
      usual = false
   )]
   bots:  bool,
}

#[derive(Default)]
struct State {
   global:  Vec<String>,
   nicks:   HashMap<u64, String>,
   extra:   Vec<String>,
   tint:    bool,
   bots:    bool,
   marked:  HashMap<u64, bool>,
   order:   VecDeque<u64>,
   pending: HashSet<u64>,
   header:  Option<Marker>,
   body:    Option<Marker>,
   hooks:   Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value.as_id().or_else(|| value.as_text()?.parse().ok())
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

fn reset_marks(state: &mut State) {
   state.marked.clear();
   state.order.clear();
   state.pending.clear();
   for decorator in [&state.header, &state.body].into_iter().flatten() {
      decorator.refresh(None);
   }
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.extra = options.extra.lines().filter_map(usable).collect();
      state.tint = options.tint;
      state.bots = options.bots;
      reset_marks(state);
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
   let rows = names::rows(
      PLUGIN,
      "SELECT CAST(v AS TEXT) FROM meta WHERE k = 'me' LIMIT 1",
      Vec::new(),
   )
   .await;
   let profile = rows
      .first()
      .and_then(|row| names::cell_text(row.first()))
      .and_then(|text| Tree::parse(&text));
   let mut global = Vec::new();
   for key in ["username", "global_name"] {
      if let Some(name) = profile
         .as_ref()
         .and_then(|me| me.field(key)?.as_text())
         .and_then(|name| usable(&name))
         && !global.contains(&name)
      {
         global.push(name);
      }
   }
   let nick_rows = names::rows(
      PLUGIN,
      "SELECT substr(k, 1, 20), json_extract(CAST(v AS TEXT), '$.nick') FROM members WHERE k LIKE ?",
      vec![format!("%:{me:020}")],
   )
   .await;
   let nicks = nick_rows
      .iter()
      .filter_map(|row| {
         let guild = names::cell_text(row.first())?.parse().ok()?;
         Some((guild, usable(&names::cell_text(row.get(1))?)?))
      })
      .collect();
   STATE.with_borrow_mut(|state| {
      state.global = global;
      state.nicks = nicks;
      reset_marks(state);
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
   if author.as_ref().and_then(|author| id_of(author.at("id"))) == Some(me) {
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
      .any(|user| id_of(user.at("id")) == Some(me));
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
   let guild = id_of(message.at("guild_id"));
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

fn remember(id: u64, marked: bool) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      let before = state.marked.insert(id, marked);
      if before.is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.marked.remove(&old);
         }
      }
      if before != Some(marked) {
         for decorator in [&state.header, &state.body].into_iter().flatten() {
            decorator.refresh(Some(id));
         }
      }
   });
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
      let header =
         marks::add(HEADER, Place::MessageHeader, 3).map_err(|err| err.name().to_owned())?;
      let body = marks::add(BODY, Place::MessageText, 0)
         .inspect_err(|err| app::note(&format!("{PLUGIN}: no text color: {}", err.name())))
         .ok();
      let all = Only::ALL;
      let hooks = match events::listen(CREATED, Event::MessageCreate, all) {
         Ok(hook) => vec![hook],
         Err(err) => {
            app::note(&format!("{PLUGIN}: no new messages: {err:?}"));
            Vec::new()
         },
      };
      STATE.with_borrow_mut(|state| {
         state.header = Some(header);
         state.body = body;
         state.hooks = hooks;
      });
      apply(&Options::load());
      app::later(LOAD_NAMES, 0);
      Ok(())
   }

   fn draw(tag: u32, id: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         if state.global.is_empty() && state.extra.is_empty() {
            return None;
         }
         let Some(marked) = state.marked.get(&id).copied() else {
            if state.pending.insert(id) {
               app::later(LOOKUP, id);
            }
            return None;
         };
         if !marked {
            return None;
         }
         if tag == BODY {
            return state.tint.then(|| {
               Drawing {
                  pieces: Vec::new(),
                  wash:   Some(0x5500_0000 | GOLD),
               }
            });
         }
         Some(Drawing {
            pieces: vec![Piece {
               text:    "said your name".to_owned(),
               color:   Some(0xFF00_0000 | GOLD),
               symbols: Vec::new(),
            }],
            wash:   None,
         })
      })
   }

   async fn later(tag: u32, id: u64) {
      if tag == LOAD_NAMES {
         load_names().await;
         return;
      }
      let marked = past::message(id)
         .await
         .is_some_and(|message| says_my_name(&message));
      remember(id, marked);
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      if let Some(id) = id_of(json.at("id")) {
         remember(id, says_my_name(&json));
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
