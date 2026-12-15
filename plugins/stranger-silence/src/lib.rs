use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   entities::MessageFlags,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   log::{
      Level,
      write,
   },
   rewrite::intercept,
   stores::{
      Cell,
      sql,
   },
};
use velacord_sdk::Event;

const FRIEND: u64 = 1;
const DM: u64 = 1;
const GROUP_DM: u64 = 3;
const MESSAGES: u32 = 1;
const FRIENDS: u32 = 2;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "groups",
      title = "Also group chats",
      description = "Messages from people who aren't your friends in group chats stay quiet too",
      default = true
   )]
   groups:  bool,
   #[setting(
      key = "allowed",
      title = "People who still notify you",
      description = "People who aren't your friends but whose messages should still notify you",
      default = "",
      ids = "users"
   )]
   allowed: String,
}

struct Cached {
   groups:  bool,
   allowed: HashSet<u64>,
}

impl From<Options> for Cached {
   fn from(options: Options) -> Self {
      Self {
         groups:  options.groups,
         allowed: options
            .allowed
            .split(|letter: char| letter == ',' || letter.is_whitespace())
            .filter_map(|part| part.trim().parse().ok())
            .collect(),
      }
   }
}

#[derive(Default)]
struct State {
   options: Option<Cached>,
   friends: HashSet<u64>,
   loaded:  bool,
   hooks:   Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn load_friends() {
   let rows = match sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM relationships".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("stranger-silence: reading friends: {err}"));
         return;
      },
   };
   let friends = rows
      .rows
      .iter()
      .filter(|row| cell_text(row.get(1)).and_then(|kind| kind.parse::<u64>().ok()) == Some(FRIEND))
      .filter_map(|row| cell_text(row.first())?.parse::<u64>().ok())
      .collect();
   STATE.with_borrow_mut(|state| {
      state.friends = friends;
      state.loaded = true;
   });
}

fn silence(payload: &Payload) -> bool {
   if payload.guild().is_some() {
      return false;
   }
   let Some(author) = payload.author() else {
      return false;
   };
   if Some(author) == current_user() {
      return false;
   }
   let json = payload.json();
   if json
      .get("author")
      .and_then(|author| author.get("bot"))
      .and_then(|bot| bot.boolean())
      .unwrap_or(false)
   {
      return false;
   }
   let kind = json.get("channel_type").and_then(|kind| kind.unsigned());
   STATE.with_borrow(|state| {
      let Some(options) = state.options.as_ref() else {
         return false;
      };
      let place_ok = match kind {
         Some(DM) => true,
         Some(GROUP_DM) => options.groups,
         _ => false,
      };
      place_ok && state.loaded && !state.friends.contains(&author) && !options.allowed.contains(&author)
   })
}

struct StrangerSilence;

#[velacord_sdk::plugin(
   grants: [rewrite],
   settings: Options,
   description: "Stops direct messages from people who aren't your friends from sending you notifications, while the messages still arrive",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerSilence {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![intercept(MESSAGES, Event::MessageCreate.name(), all)?];
      for event in ["RELATIONSHIP_ADD", "RELATIONSHIP_REMOVE"] {
         match subscribe(FRIENDS, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("stranger-silence: no {event}: {err:?}")),
         }
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.options = Some(Options::load().into());
      });
      load_friends().await;
      Ok(())
   }

   fn rewrite(tag: u32, payload: &Payload) -> Verdict {
      if tag == MESSAGES && silence(payload) && let Some(message) = payload.message() {
         if let Err(err) = message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS) {
            write(Level::Warn, &format!("stranger-silence: making a message quiet: {err:?}"));
         }
      }
      Verdict::Keep
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      let Some(user) = json.get("id").and_then(|id| id.unsigned()) else {
         return;
      };
      let friend = payload.event() == "RELATIONSHIP_ADD" && json.get("type").and_then(|kind| kind.unsigned()) == Some(FRIEND);
      STATE.with_borrow_mut(|state| {
         if friend {
            state.friends.insert(user);
         } else if payload.event() == "RELATIONSHIP_REMOVE" {
            state.friends.remove(&user);
         }
      });
   }

   async fn account_switched(_user: u64) {
      STATE.with_borrow_mut(|state| state.loaded = false);
      load_friends().await;
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.options = Some(options.into()));
   }
}
