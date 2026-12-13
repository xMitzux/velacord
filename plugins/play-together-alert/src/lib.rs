mod cache;
mod opts;
mod presence;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::now,
   log::{
      Level,
      write,
   },
   settings::{
      Value as SettingValue,
      define,
   },
   ui::notify,
};

const HOOK_PRESENCE: u32 = 1;
const COOLDOWN_MS: u64 = 3 * 3_600_000;

#[derive(Clone, Default)]
struct Options {
   threshold: usize,
   ignored:   HashSet<String>,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   options: Option<Options>,
   alerted: HashMap<String, u64>,
   armed:   HashSet<String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_options() -> Options {
   Options {
      threshold: opts::count("threshold", 3).max(2) as usize,
      ignored:   opts::words("ignored", "")
         .split(',')
         .map(|game| game.trim().to_lowercase())
         .filter(|game| !game.is_empty())
         .collect(),
   }
}

fn options() -> Options {
   STATE.with_borrow_mut(|state| state.options.get_or_insert_with(load_options).clone())
}

fn players() -> HashMap<String, Vec<u64>> {
   let mut games: HashMap<String, Vec<u64>> = HashMap::new();
   for (user, presence) in presence::everyone() {
      if !presence::is_friend(user) {
         continue;
      }
      if let Some(game) = presence.game() {
         games.entry(game.name.clone()).or_default().push(user);
      }
   }
   games
}

async fn check(quiet: bool) {
   let options = options();
   let at = now();
   let games = players();
   let mut due = Vec::new();
   STATE.with_borrow_mut(|state| {
      state.armed.retain(|game| games.get(game).is_some_and(|list| list.len() * 2 >= options.threshold));
      for (game, list) in &games {
         if list.len() < options.threshold || options.ignored.contains(&game.to_lowercase()) {
            continue;
         }
         if !state.armed.insert(game.clone()) {
            continue;
         }
         if quiet {
            state.alerted.insert(game.clone(), at);
            continue;
         }
         if state.alerted.get(game).is_some_and(|last| at.saturating_sub(*last) < COOLDOWN_MS) {
            continue;
         }
         state.alerted.insert(game.clone(), at);
         due.push((game.clone(), list.clone()));
      }
   });
   for (game, list) in due {
      let mut names = Vec::new();
      for user in list.iter().take(4) {
         names.push(cache::user_name(*user).await);
      }
      let more = list.len().saturating_sub(4);
      let who = if more > 0 {
         format!("{} and {more} more", names.join(", "))
      } else if names.len() > 1 {
         let last = names.pop().unwrap_or_default();
         format!("{} and {last}", names.join(", "))
      } else {
         names.join("")
      };
      notify(
         &format!("{} friends are playing {game}", list.len()),
         Some(&format!("{who} are playing {game} right now. A good moment to join them.")),
         false,
      );
   }
}

struct PlayTogetherAlert;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Tells you when several of your friends are playing the same game at the same time, so you can join in",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for PlayTogetherAlert {
   async fn init() -> Result<(), String> {
      define(&[
         opts::picker(
            "threshold",
            "Tell me when this many play",
            "How many friends need to play the same game at once",
            &[("2", "2 friends"), ("3", "3 friends"), ("4", "4 friends"), ("5", "5 friends")],
            "3",
         ),
         opts::text("ignored", "Ignore these games", "Game names separated by commas", ""),
      ]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in presence::EVENTS {
         match subscribe(HOOK_PRESENCE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share what friends are doing".to_owned());
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.options = Some(load_options());
      });
      presence::load_friends().await;
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let seen = presence::handle(&payload.event(), &payload.json());
      if seen.is_empty() {
         return;
      }
      let quiet = !presence::seeded()
         || seen.iter().all(|seen| seen.seeding)
         || seen.iter().all(|seen| seen.started().iter().all(|act| !act.fresh()));
      check(quiet).await;
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| {
         state.options = Some(load_options());
         state.armed.clear();
      });
      check(true).await;
   }
}
