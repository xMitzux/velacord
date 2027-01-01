mod opts;

use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   app,
   events,
   events::Heard,
   friends,
   names,
   options,
   options::OptionRow,
   screen,
   screen::Note,
};

const HOOK_PRESENCE: u32 = 1;
const REST_BETWEEN: u64 = 3 * 3_600_000;

#[derive(Clone, Default)]
struct Options {
   threshold: usize,
   ignored:   HashSet<String>,
}

#[derive(Default)]
struct State {
   options: Option<Options>,
   alerted: HashMap<String, u64>,
   armed:   HashSet<String>,
}

velacord_sdk::memory! {
   STATE: State;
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
   for (user, presence) in friends::everyone() {
      if !friends::is_friend(user) {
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
   let at = app::clock();
   let games = players();
   let mut due = Vec::new();
   STATE.with_borrow_mut(|state| {
      state.armed.retain(|game| {
         games
            .get(game)
            .is_some_and(|list| list.len() * 2 >= options.threshold)
      });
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
         if state
            .alerted
            .get(game)
            .is_some_and(|last| at.saturating_sub(*last) < REST_BETWEEN)
         {
            continue;
         }
         state.alerted.insert(game.clone(), at);
         due.push((game.clone(), list.clone()));
      }
   });
   for (game, list) in due {
      let mut names = Vec::new();
      for user in list.iter().take(4) {
         names.push(names::person(*user).await);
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
      screen::notify(&Note::new(
         &format!("{} friends are playing {game}", list.len()),
         &format!("{who} are playing {game} right now. A good moment to join them."),
      ));
   }
}

struct PlayTogetherAlert;

#[velacord_sdk::plugin(
   description: "Tells you when several of your friends are playing the same game at the same time, so you can join in",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for PlayTogetherAlert {
   async fn start() -> Result<(), String> {
      options::show(&[
         OptionRow::one_of(
            [
               "threshold",
               "Tell me when this many play",
               "How many friends need to play the same game at once",
            ],
            "3",
            &[
               ["2", "2 friends"],
               ["3", "3 friends"],
               ["4", "4 friends"],
               ["5", "5 friends"],
            ],
         ),
         OptionRow::line(
            [
               "ignored",
               "Ignore these games",
               "Game names separated by commas",
            ],
            "",
         ),
      ]);
      if !events::watch(friends::EVENTS.map(|event| (HOOK_PRESENCE, event))) {
         return Err("This Discord version doesn't share what friends are doing".to_owned());
      }
      STATE.with_borrow_mut(|state| {
         state.options = Some(load_options());
      });
      friends::load().await;
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let seen = friends::handle(&payload.name, payload);
      if seen.is_empty() {
         return;
      }
      let quiet = !friends::seeded()
         || seen.iter().all(|seen| seen.seeding)
         || seen
            .iter()
            .all(|seen| seen.started().iter().all(|act| !act.fresh()));
      check(quiet).await;
   }

   async fn changed(_key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| {
         state.options = Some(load_options());
         state.armed.clear();
      });
      check(true).await;
   }

   async fn account(_user: u64) {
      friends::switched().await;
   }
}
