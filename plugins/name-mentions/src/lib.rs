mod names;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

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
   log::{
      Level,
      write,
   },
   stores::find_message,
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "extra",
      title = "Other names you go by",
      description = "Nicknames or short forms people use for you, one per line. Your username, display name and server nicknames are included already",
      default = "",
      multiline
   )]
   extra: String,
   #[setting(
      key = "tint",
      title = "Color the message text too",
      description = "Gives those messages a light gold shade",
      default = true
   )]
   tint:  bool,
   #[setting(
      key = "bots",
      title = "Include bots",
      description = "Also mark messages from bots that say your name",
      default = false
   )]
   bots:  bool,
}

#[derive(Default)]
struct State {
   global:    Vec<String>,
   nicks:     HashMap<u64, String>,
   extra:     Vec<String>,
   tint:      bool,
   bots:      bool,
   marked:    HashMap<u64, bool>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   header:    Option<Decorator>,
   body:      Option<Decorator>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn usable(name: &str) -> Option<String> {
   let name = name.trim().to_lowercase();
   (name.chars().filter(|letter| letter.is_alphanumeric()).count() >= SHORTEST_NAME).then_some(name)
}

fn reset_marks(state: &mut State) {
   state.marked.clear();
   state.order.clear();
   state.pending.clear();
   for decorator in [&state.header, &state.body].into_iter().flatten() {
      decorator.invalidate(None);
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
   let mut me = current_user();
   for _ in 0..90 {
      if me.is_some() {
         break;
      }
      sleep(2000).await;
      me = current_user();
   }
   let Some(me) = me else {
      write(Level::Info, &format!("{PLUGIN}: no account yet"));
      return;
   };
   let rows = names::rows(PLUGIN, "SELECT CAST(v AS TEXT) FROM meta WHERE k = 'me' LIMIT 1", Vec::new()).await;
   let profile = rows.first().and_then(|row| names::cell_text(row.first())).and_then(|text| Value::parse(&text));
   let mut global = Vec::new();
   for key in ["username", "global_name"] {
      if let Some(name) = profile.as_ref().and_then(|me| me.get(key)?.text()).and_then(|name| usable(&name))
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
      let bounded = |letter: Option<char>| letter.is_none_or(|letter| !letter.is_alphanumeric() && letter != '_');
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

fn says_my_name(message: &Value) -> bool {
   let Some(me) = current_user() else {
      return false;
   };
   let author = message.get("author");
   if author.as_ref().and_then(|author| id_of(author.get("id"))) == Some(me) {
      return false;
   }
   let bot = author
      .as_ref()
      .and_then(|author| author.get("bot"))
      .and_then(|bot| bot.boolean())
      .unwrap_or(false);
   let pinged = message
      .get("mentions")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .any(|user| id_of(user.get("id")) == Some(me));
   let everyone = message.get("mention_everyone").and_then(|flag| flag.boolean()).unwrap_or(false);
   if pinged || everyone {
      return false;
   }
   let content = message.get("content").and_then(|content| content.text()).unwrap_or_default();
   if content.is_empty() {
      return false;
   }
   let text = content
      .split_whitespace()
      .filter(|word| !word.contains("://") && !word.starts_with("<@"))
      .collect::<Vec<_>>()
      .join(" ")
      .to_lowercase();
   let guild = id_of(message.get("guild_id"));
   STATE.with_borrow(|state| {
      if bot && !state.bots {
         return false;
      }
      let nick = guild.and_then(|guild| state.nicks.get(&guild));
      state.global.iter().chain(nick).chain(state.extra.iter()).any(|name| has_word(&text, name))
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
            decorator.invalidate(Some(id));
         }
      }
   });
}

struct NameMentions;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   description: "Marks messages that say your name without pinging you, so you notice when people talk about you",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NameMentions {
   async fn init() -> Result<(), String> {
      let header = decorate(HEADER, Decoration::MessageHeader.name(), 3).map_err(|err| err.name().to_owned())?;
      let body = decorate(BODY, Decoration::MessageText.name(), 0)
         .inspect_err(|err| write(Level::Info, &format!("{PLUGIN}: no text color: {}", err.name())))
         .ok();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = match subscribe(CREATED, Event::MessageCreate.name(), all) {
         Ok(hook) => vec![hook],
         Err(err) => {
            write(Level::Info, &format!("{PLUGIN}: no new messages: {err:?}"));
            Vec::new()
         },
      };
      STATE.with_borrow_mut(|state| {
         state.header = Some(header);
         state.body = body;
         state.hooks = hooks;
      });
      apply(&Options::load());
      defer(LOAD_NAMES, 0);
      Ok(())
   }

   fn render(tag: u32, id: u64) -> Option<Rendered> {
      STATE.with_borrow_mut(|state| {
         if state.global.is_empty() && state.extra.is_empty() {
            return None;
         }
         let Some(marked) = state.marked.get(&id).copied() else {
            if state.pending.insert(id) {
               defer(LOOKUP, id);
            }
            return None;
         };
         if !marked {
            return None;
         }
         if tag == BODY {
            return state.tint.then(|| Rendered {
               pieces: Vec::new(),
               tint:   Some(0x5500_0000 | GOLD),
            });
         }
         Some(Rendered {
            pieces: vec![Piece {
               text:  "said your name".to_owned(),
               color: Some(0xFF00_0000 | GOLD),
               icons: Vec::new(),
            }],
            tint:   None,
         })
      })
   }

   async fn deferred(tag: u32, id: u64) {
      if tag == LOAD_NAMES {
         load_names().await;
         return;
      }
      let marked = find_message(id).await.is_some_and(|message| says_my_name(&message.json()));
      remember(id, marked);
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      if let Some(id) = id_of(json.get("id")) {
         remember(id, says_my_name(&json));
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
