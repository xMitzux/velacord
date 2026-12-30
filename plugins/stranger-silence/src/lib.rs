use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   app,
   data::mark,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   past,
};

const FRIEND: u64 = 1;
const DM: u64 = 1;
const GROUP_CHAT: u64 = 3;
const MESSAGES: u32 = 1;
const FRIENDS: u32 = 2;

velacord_sdk::options! {
   groups = switch(on),
      "Also group chats",
      "Messages from people who aren't your friends in group chats stay quiet too";

   allowed = people,
      "People who still notify you",
      "People who aren't your friends but whose messages should still notify you";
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
}

velacord_sdk::memory! {
   STATE: State;
}

async fn load_friends() {
   let rows = match past::ask(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.type') FROM relationships".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::warn(&format!("stranger-silence: reading friends: {err}"));
         return;
      },
   };
   let friends = rows
      .rows
      .iter()
      .filter(|row| row.number::<u64>(1) == Some(FRIEND))
      .filter_map(|row| row.number::<u64>(0))
      .collect();
   STATE.with_borrow_mut(|state| {
      state.friends = friends;
      state.loaded = true;
   });
}

fn silence(payload: &Heard) -> bool {
   if payload.guild().is_some() {
      return false;
   }
   let Some(author) = payload.author() else {
      return false;
   };
   if Some(author) == app::me() {
      return false;
   }
   let sender = payload.message().and_then(|message| message.at("author"));
   if sender.is_some_and(|sender| sender.truth("bot").unwrap_or(false)) {
      return false;
   }
   let kind = payload.id("channel_type");
   STATE.with_borrow(|state| {
      let Some(options) = state.options.as_ref() else {
         return false;
      };
      let place_ok = match kind {
         Some(DM) => true,
         Some(GROUP_CHAT) => options.groups,
         _ => false,
      };
      place_ok
         && state.loaded
         && !state.friends.contains(&author)
         && !options.allowed.contains(&author)
   })
}

struct StrangerSilence;

#[velacord_sdk::plugin(
   options: Options,
   description: "Stops direct messages from people who aren't your friends from sending you notifications, while the messages still arrive",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerSilence {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen_first(MESSAGES, Event::MessageCreate, all).hold()?;
      events::watch([
         (FRIENDS, "RELATIONSHIP_ADD"),
         (FRIENDS, "RELATIONSHIP_REMOVE"),
      ]);
      STATE.with_borrow_mut(|state| {
         state.options = Some(Options::load().into());
      });
      load_friends().await;
      Ok(())
   }

   fn passes(tag: u32, payload: &Heard) -> bool {
      if tag == MESSAGES
         && silence(payload)
         && let Some(message) = payload.message()
      {
         if let Err(err) = message.set_marks(message.marks() | mark::SILENT) {
            app::warn(&format!(
               "stranger-silence: making a message quiet: {err:?}"
            ));
         }
      }
      true
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      let Some(user) = json.id("id") else {
         return;
      };
      let friend = payload.name.clone() == "RELATIONSHIP_ADD" && json.id("type") == Some(FRIEND);
      STATE.with_borrow_mut(|state| {
         if friend {
            state.friends.insert(user);
         } else if payload.name.clone() == "RELATIONSHIP_REMOVE" {
            state.friends.remove(&user);
         }
      });
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| state.loaded = false);
      load_friends().await;
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.options = Some(options.into()));
   }
}
