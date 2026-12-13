mod cache;
mod clock;
mod notice;
mod opts;
mod presence;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
   },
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
   ui::{
      notify,
      toast,
   },
};

const MESSAGES: u32 = 1;
const COUNT: u32 = 2;
const MINE: u32 = 3;
const SHORT_GAME_MS: u64 = 2 * 60_000;

#[derive(Clone, Default)]
struct Options {
   friend_dms: bool,
   summary:    bool,
   allowed:    HashSet<u64>,
   games:      Vec<String>,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   options: Options,
   playing: Option<(String, u64)>,
   friends: HashSet<u64>,
   tally:   notice::Tally,
   roles:   HashMap<u64, HashSet<u64>>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_options() -> Options {
   Options {
      friend_dms: opts::flag("friendDms", true),
      summary:    opts::flag("summary", true),
      allowed:    cache::id_list(&opts::words("allowed", "")),
      games:      opts::words("games", "")
         .split(',')
         .map(|game| game.trim().to_lowercase())
         .filter(|game| !game.is_empty())
         .collect(),
   }
}

fn counts(options: &Options, game: &str) -> bool {
   let game = game.to_lowercase();
   options.games.is_empty() || options.games.iter().any(|wanted| game.contains(wanted.as_str()))
}

fn update_game() {
   let options = STATE.with_borrow(|state| state.options.clone());
   let game = presence::mine()
      .and_then(|mine| mine.game().map(|game| game.name.clone()))
      .filter(|game| counts(&options, game));
   let ended = STATE.with_borrow_mut(|state| {
      match (&state.playing, &game) {
         (Some((old, _)), Some(new)) if old == new => None,
         (None, None) => None,
         (_, Some(new)) => {
            let ended = state.playing.take();
            state.playing = Some((new.clone(), now()));
            if ended.is_none() {
               state.tally = notice::Tally::default();
            }
            None
         },
         (Some(_), None) => {
            let (name, since) = state.playing.take()?;
            Some((name, since, std::mem::take(&mut state.tally)))
         },
      }
   });
   if let Some((game, since, tally)) = ended {
      if !options.summary || now().saturating_sub(since) < SHORT_GAME_MS {
         return;
      }
      if tally.is_empty() {
         toast(&format!("Done with {game}? Nothing that would have pinged you came in"));
      } else {
         notify(
            &format!(
               "While you played {game}: {}",
               cache::plural(tally.total, "notification", "notifications")
            ),
            Some(&format!(
               "{} You played for {}.",
               tally.summary(),
               clock::span(now().saturating_sub(since))
            )),
            false,
         );
      }
   }
}

fn let_through(state: &State, author: u64, ping: notice::Ping) -> bool {
   state.options.allowed.contains(&author)
      || (state.options.friend_dms && ping == notice::Ping::Direct && state.friends.contains(&author))
}

fn hold_back(payload: &Payload) -> bool {
   let (Some(me), Some(author)) = (current_user(), payload.author()) else {
      return false;
   };
   if author == me || notice::already_silent(payload) {
      return false;
   }
   let ping = notice::classify(&payload.json(), me);
   STATE.with_borrow(|state| state.playing.is_some() && !let_through(state, author, ping))
}

async fn my_roles(guild: u64, me: u64) -> HashSet<u64> {
   if let Some(roles) = STATE.with_borrow(|state| state.roles.get(&guild).cloned()) {
      return roles;
   }
   let roles = cache::my_roles(guild, me).await;
   STATE.with_borrow_mut(|state| state.roles.insert(guild, roles.clone()));
   roles
}

async fn count(payload: &Payload) {
   let (Some(me), Some(author), Some(channel)) = (current_user(), payload.author(), payload.channel()) else {
      return;
   };
   let json = payload.json();
   let ping = notice::classify(&json, me);
   let skip = author == me || STATE.with_borrow(|state| state.playing.is_none() || let_through(state, author, ping));
   if skip {
      return;
   }
   match ping {
      notice::Ping::Direct | notice::Ping::Group => {
         let name = notice::author_name(&json);
         STATE.with_borrow_mut(|state| state.tally.add_person(&name));
      },
      notice::Ping::Mention | notice::Ping::Reply | notice::Ping::Everyone => {
         let place = cache::place_label(channel, notice::guild_of(&json)).await;
         STATE.with_borrow_mut(|state| state.tally.add_place(&place));
      },
      notice::Ping::Role => {
         let Some(guild) = notice::guild_of(&json) else {
            return;
         };
         let mine = my_roles(guild, me).await;
         if notice::role_mentions(&json).iter().any(|role| mine.contains(role)) {
            let place = cache::place_label(channel, Some(guild)).await;
            STATE.with_borrow_mut(|state| state.tally.add_place(&place));
         }
      },
      notice::Ping::Plain => {},
   }
}

struct GameQuiet;

#[velacord_sdk::plugin(
   grants: [rewrite],
   description: "Keeps notifications quiet while you play a game, without changing your status, and tells you what you missed when you stop",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GameQuiet {
   async fn init() -> Result<(), String> {
      define(&[
         opts::switch(
            "friendDms",
            "Friends' direct messages still notify",
            "Direct messages from friends still ping you while you play",
            true,
         ),
         opts::switch("summary", "Tell me what I missed", "Show a short summary when you stop playing", true),
         opts::text("allowed", "People who always notify you", "These people can always notify you while you play", ""),
         opts::text(
            "games",
            "Only for these games",
            "Game names separated by commas. Leave empty for every game",
            "",
         ),
      ]);
      opts::id_lists(&[("allowed", IdKind::Users)]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![intercept(MESSAGES, "MESSAGE_CREATE", all)?];
      for (tag, event) in [
         (COUNT, "MESSAGE_CREATE"),
         (MINE, "SESSIONS_REPLACE"),
         (MINE, "READY"),
         (MINE, "RELATIONSHIP_ADD"),
         (MINE, "RELATIONSHIP_REMOVE"),
      ] {
         match subscribe(tag, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      let friends = cache::friends().await.unwrap_or_default();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.options = load_options();
         state.friends = friends;
      });
      update_game();
      Ok(())
   }

   fn rewrite(tag: u32, payload: &Payload) -> Verdict {
      if tag == MESSAGES && hold_back(payload) {
         notice::silence(payload);
      }
      Verdict::Keep
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      match tag {
         COUNT => count(payload).await,
         MINE => {
            let event = payload.event();
            let json = payload.json();
            presence::handle(&event, &json);
            let user = cache::id(&json, "id");
            let friend = json.get("type").and_then(|kind| kind.integer()) == Some(cache::FRIEND);
            STATE.with_borrow_mut(|state| match (event.as_str(), user) {
               ("READY", _) if presence::friends_loaded() => {
                  state.friends = presence::friends().into_iter().collect();
               },
               ("RELATIONSHIP_ADD", Some(user)) if friend => {
                  state.friends.insert(user);
               },
               ("RELATIONSHIP_REMOVE", Some(user)) => {
                  state.friends.remove(&user);
               },
               _ => {},
            });
            update_game();
         },
         _ => {},
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| state.options = load_options());
      update_game();
   }
}
