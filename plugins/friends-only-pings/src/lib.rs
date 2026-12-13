mod cache;
mod notice;
mod opts;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::{
   commands_handler::Outcome,
   rewrite_handler::Verdict,
};
use velacord::plugin::{
   commands::{
      Command,
      register,
   },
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
   settings::{
      IdKind,
      Value as SettingValue,
      define,
   },
   storage,
   types::Place,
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
   hooks:    Vec<Subscription>,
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

fn should_silence(payload: &Payload) -> bool {
   let Some(me) = current_user() else {
      return false;
   };
   let Some(author) = payload.author() else {
      return false;
   };
   if author == me || notice::already_silent(payload) {
      return false;
   }
   let json = payload.json();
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
   grants: [rewrite],
   description: "Only your friends can notify you: mentions, replies and messages from everyone else still arrive, just without a sound or popup, switched with /friendsonly",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FriendsOnlyPings {
   async fn init() -> Result<(), String> {
      define(&[
         opts::switch(
            "dms",
            "Also direct messages",
            "Direct messages and group chats from people who aren't your friends stay quiet too",
            true,
         ),
         opts::switch("bots", "Let bots through", "Bots and webhooks can still notify you", false),
         opts::text("people", "People who still notify you", "People who aren't your friends but may still notify you", ""),
         opts::text("servers", "Servers that still notify you", "In these servers everyone can still notify you", ""),
      ]);
      opts::id_lists(&[("people", IdKind::Users), ("servers", IdKind::Servers)]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![intercept(MESSAGES, "MESSAGE_CREATE", all)?];
      for event in ["RELATIONSHIP_ADD", "RELATIONSHIP_REMOVE"] {
         match subscribe(FRIENDS, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("no {event}: {err:?}")),
         }
      }
      let command = register(COMMAND, "friendsonly", "Pause or resume friends-only notifications", None)
         .inspect_err(|err| write(Level::Info, &format!("no /friendsonly: {err:?}")))
         .ok();
      let paused = storage::get(PAUSED_KEY).is_some_and(|text| text == "true");
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.options = load_options();
         state.paused = paused;
      });
      load_friends().await;
      Ok(())
   }

   fn rewrite(tag: u32, payload: &Payload) -> Verdict {
      if tag == MESSAGES && should_silence(payload) && notice::silence(payload) {
         let pinged = current_user().is_some_and(|me| notice::classify(&payload.json(), me).notifies());
         if pinged {
            STATE.with_borrow_mut(|state| state.silenced += 1);
         }
      }
      Verdict::Keep
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      let Some(user) = cache::id(&json, "id") else {
         return;
      };
      let friend = json.get("type").and_then(|kind| kind.integer()) == Some(cache::FRIEND);
      STATE.with_borrow_mut(|state| {
         if payload.event() == "RELATIONSHIP_ADD" && friend {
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

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      let (paused, silenced) = STATE.with_borrow_mut(|state| {
         state.paused = !state.paused;
         let silenced = state.silenced;
         if !state.paused {
            state.silenced = 0;
         }
         (state.paused, silenced)
      });
      if let Err(err) = storage::set(PAUSED_KEY, if paused { "true" } else { "false" }) {
         write(Level::Warn, &format!("saving the pause: {}", err.name()));
      }
      Outcome::Reply(if paused {
         format!(
            "Friends-only notifications are paused, everyone can notify you again. {} stayed quiet while it was on.",
            cache::plural(silenced, "message", "messages")
         )
      } else {
         "Friends-only notifications are on again. Only your friends can notify you now.".to_owned()
      })
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| state.options = load_options());
   }
}
