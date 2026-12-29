mod cache;
mod clock;
mod opts;
mod presence;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   app,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   options,
   screen::{
      self,
      Note,
   },
};

const HOOK_PRESENCE: u32 = 1;
const REPEAT_MS: u64 = 30 * 60_000;

#[derive(Clone, Default)]
struct Options {
   people: HashSet<u64>,
   games:  Vec<String>,
   stops:  bool,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   options: Option<Options>,
   last:    HashMap<(u64, String), u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_options() -> Options {
   Options {
      people: cache::id_list(&opts::words("people", "")),
      games:  opts::words("games", "")
         .split(',')
         .map(|game| game.trim().to_lowercase())
         .filter(|game| !game.is_empty())
         .collect(),
      stops:  opts::flag("stops", false),
   }
}

fn options() -> Options {
   STATE.with_borrow_mut(|state| state.options.get_or_insert_with(load_options).clone())
}

fn apply_options() {
   let options = load_options();
   presence::also_follow(options.people.clone());
   STATE.with_borrow_mut(|state| state.options = Some(options));
}

fn game_wanted(options: &Options, game: &str) -> bool {
   let game = game.to_lowercase();
   options.games.is_empty()
      || options
         .games
         .iter()
         .any(|wanted| game.contains(wanted.as_str()))
}

async fn on_seen(seen: presence::Seen) {
   let options = options();
   if !options.people.contains(&seen.user) || seen.seeding || !seen.known_before() {
      return;
   }
   let at = app::clock();
   for act in seen
      .started()
      .iter()
      .filter(|act| act.kind == presence::PLAYING)
   {
      if !act.fresh() || !game_wanted(&options, &act.name) {
         continue;
      }
      let key = (seen.user, act.name.clone());
      let fresh = STATE.with_borrow_mut(|state| {
         let fresh = state
            .last
            .get(&key)
            .is_none_or(|last| at.saturating_sub(*last) >= REPEAT_MS);
         state.last.insert(key, at);
         fresh
      });
      if fresh {
         let name = cache::user_name(seen.user).await;
         let mut body = format!("Started at {}", clock::time(at));
         if let Some(detail) = act.state.as_ref().or(act.details.as_ref()) {
            body.push_str(&format!(" \u{b7} {detail}"));
         }
         screen::notify(&Note::new(
            &format!("{name} started playing {}", act.name),
            &body,
         ));
      }
   }
   if options.stops {
      for act in seen
         .stopped()
         .iter()
         .filter(|act| act.kind == presence::PLAYING)
      {
         if !game_wanted(&options, &act.name) {
            continue;
         }
         let name = cache::user_name(seen.user).await;
         let played = act
            .started
            .filter(|started| *started <= at)
            .map(|started| format!("Played for {}", clock::span(at - started)));
         screen::notify(&Note::new(
            &format!("{name} stopped playing {}", act.name),
            played.as_deref().unwrap_or_default(),
         ));
      }
   }
}

struct GameAlerts;

#[velacord_sdk::plugin(
   description: "Tells you when people you pick start playing a game, or only the games you name",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GameAlerts {
   async fn start() -> Result<(), String> {
      options::show(&[
         opts::text("people", "People", "The people to follow", ""),
         opts::text(
            "games",
            "Only these games",
            "Game names separated by commas. Leave empty for any game",
            "",
         ),
         opts::switch(
            "stops",
            "Also when they stop",
            "Tell me when they stop playing too",
            false,
         ),
      ]);
      opts::people(&["people"]);
      apply_options();
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in presence::EVENTS {
         match events::listen(HOOK_PRESENCE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share what people are playing".to_owned());
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      presence::load_friends().await;
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      for seen in presence::handle(&payload.name.clone(), payload) {
         on_seen(seen).await;
      }
   }

   async fn changed(_key: String, _value: options::Value) {
      apply_options();
   }
}
