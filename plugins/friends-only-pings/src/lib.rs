mod cache;
mod notice;
mod opts;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord_sdk::{
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   options::{
      self,
      IdKind,
   },
   store,
};

const MESSAGES: u32 = 1;
const FRIENDS: u32 = 2;
const COMMAND: u32 = 3;
const PAUSED_KEY: &str = "paused";

#[derive(Clone, Default)]
struct Options {
   allowed_people:  HashSet<u64>,
   allowed_servers: HashSet<u64>,
   dms:             bool,
   bots:            bool,
}

#[derive(Default)]
struct State {
   hooks:    Vec<Listener>,
   command:  Option<Command>,
   options:  Options,
   friends:  HashSet<u64>,
   loaded:   bool,
   paused:   bool,
   silenced: u64,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_options() -> Options {
   Options {
      allowed_people:  cache::id_list(&opts::words("people", "")),
      allowed_servers: cache::id_list(&opts::words("servers", "")),
      dms:             opts::flag("dms", true),
      bots:            opts::flag("bots", false),
   }
}

async fn load_friends() {
   if let Some(friends) = cache::friends().await {
      STATE.with_borrow_mut(|state| {
         state.friends = friends;
         state.loaded = true;
      });
   }
}

fn should_silence(payload: &Heard) -> bool {
   let Some(me) = app::me() else {
      return false;
   };
   let Some(author) = payload.author() else {
      return false;
   };
   if author == me || notice::already_silent(payload) {
      return false;
   }
   let json = payload;
   STATE.with_borrow(|state| {
      if state.paused || !state.loaded || state.friends.contains(&author) {
         return false;
      }
      let options = &state.options;
      if options.allowed_people.contains(&author) {
         return false;
      }
      if notice::from_bot(&json) && options.bots {
         return false;
      }
      match notice::guild_of(&json) {
         Some(guild) => !options.allowed_servers.contains(&guild),
         None => options.dms,
      }
   })
}

struct FriendsOnlyPings;

#[velacord_sdk::plugin(
   description: "Only your friends can notify you: mentions, replies and messages from everyone else still arrive, just without a sound or popup, switched with /friendsonly",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FriendsOnlyPings {
   async fn start() -> Result<(), String> {
      options::show(&[
         opts::switch(
            "dms",
            "Also direct messages",
            "Direct messages and group chats from people who aren't your friends stay quiet too",
            true,
         ),
         opts::switch(
            "bots",
            "Let bots through",
            "Bots and webhooks can still notify you",
            false,
         ),
         opts::text(
            "people",
            "People who still notify you",
            "People who aren't your friends but may still notify you",
            "",
         ),
         opts::text(
            "servers",
            "Servers that still notify you",
            "In these servers everyone can still notify you",
            "",
         ),
      ]);
      opts::id_lists(&[("people", IdKind::People), ("servers", IdKind::Servers)]);
      let all = Only::ALL;
      let mut hooks = vec![events::listen_first(MESSAGES, "MESSAGE_CREATE", all)?];
      for event in ["RELATIONSHIP_ADD", "RELATIONSHIP_REMOVE"] {
         match events::listen(FRIENDS, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("no {event}: {err:?}")),
         }
      }
      let command = commands::add(
         COMMAND,
         "friendsonly",
         "Pause or resume friends-only notifications",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /friendsonly: {err:?}")))
      .ok();
      let paused = store::read(PAUSED_KEY).is_some_and(|text| text == "true");
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.options = load_options();
         state.paused = paused;
      });
      load_friends().await;
      Ok(())
   }

   fn passes(tag: u32, payload: &Heard) -> bool {
      if tag == MESSAGES && should_silence(payload) && notice::silence(payload) {
         let pinged = app::me().is_some_and(|me| notice::classify(payload, me).notifies());
         if pinged {
            STATE.with_borrow_mut(|state| state.silenced += 1);
         }
      }
      true
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      let Some(user) = cache::id(&json, "id") else {
         return;
      };
      let friend = json.whole("type") == Some(cache::FRIEND);
      STATE.with_borrow_mut(|state| {
         if payload.name.clone() == "RELATIONSHIP_ADD" && friend {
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

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      let (paused, silenced) = STATE.with_borrow_mut(|state| {
         state.paused = !state.paused;
         let silenced = state.silenced;
         if !state.paused {
            state.silenced = 0;
         }
         (state.paused, silenced)
      });
      if let Err(err) = store::write(PAUSED_KEY, if paused { "true" } else { "false" }) {
         app::warn(&format!("saving the pause: {}", err.name()));
      }
      commands::Answer::Reply(if paused {
         format!(
            "Friends-only notifications are paused, everyone can notify you again. {} stayed quiet while it was on.",
            cache::plural(silenced, "message", "messages")
         )
      } else {
         "Friends-only notifications are on again. Only your friends can notify you now.".to_owned()
      })
   }

   async fn changed(_key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| state.options = load_options());
   }
}
