mod cache;
mod clock;
mod opts;
mod page;
mod presence;
use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::BTreeMap,
};

use velacord_sdk::{
   Spot,
   app,
   build,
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
   options,
   screen,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const HOOK_PRESENCE: u32 = 1;
const HOOK_REFRESH: u32 = 2;
const COMMAND: u32 = 3;
const PAGE_ROOT: u32 = 10;
const RELOAD: u32 = 11;
const REFRESH_MS: u32 = 3000;
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;
const PINK: u32 = 0xEB_459E;
const RED: u32 = 0xED_4245;

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   command: Option<Command>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static WAITING: Flag<bool> = const { Flag::new(false) };
}

fn since(act: &presence::Act) -> String {
   match act.started {
      Some(started) if started <= app::clock() => {
         format!(" \u{b7} for {}", clock::span(app::clock() - started))
      },
      _ => String::new(),
   }
}

async fn build() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let friends = presence::everyone()
      .into_iter()
      .filter(|(user, presence)| presence::is_friend(*user) && presence.online())
      .collect::<Vec<_>>();
   let mut games: BTreeMap<String, Vec<(u64, presence::Act)>> = BTreeMap::new();
   let mut music = Vec::new();
   let mut other = Vec::new();
   for (user, presence) in &friends {
      for act in &presence.acts {
         match act.kind {
            presence::PLAYING => {
               games
                  .entry(act.name.clone())
                  .or_default()
                  .push((*user, act.clone()))
            },
            presence::LISTENING => music.push((*user, act.clone())),
            _ => other.push((*user, act.clone())),
         }
      }
   }
   let mut games = games.into_iter().collect::<Vec<_>>();
   games.sort_by_key(|(name, players)| (std::cmp::Reverse(players.len()), name.to_lowercase()));
   let playing = games
      .iter()
      .map(|(_, players)| players.len())
      .sum::<usize>();
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat(
         "Friends online",
         &friends.len().to_string(),
         None,
         Some(GREEN),
      ),
   );
   build::add(
      &tiles,
      build::stat("Playing", &playing.to_string(), None, Some(VIOLET)),
   );
   build::add(
      &tiles,
      build::stat("Listening", &music.len().to_string(), None, Some(PINK)),
   );
   match games.first() {
      Some((name, players)) if players.len() > 1 => {
         build::add(
            &tiles,
            build::stat(
               "Most played now",
               name,
               Some(&format!("{} friends", players.len())),
               Some(BLUE),
            ),
         );
      },
      _ => {},
   }
   column.put(&tiles, None);
   build::add(&column, build::button(RELOAD, "Refresh", ButtonLook::Bare));
   if friends.is_empty() {
      build::add(
         &column,
         build::text(
            if presence::seeded() {
               "None of your friends is online right now."
            } else {
               "Still learning what your friends are doing. This fills in a few seconds after Discord connects."
            },
            Lettering::Quiet,
         ),
      );
      return Some(column);
   }
   for (game, players) in &games {
      let card = build::card(
         Some(&format!("{game} \u{b7} {}", players.len())),
         Some(VIOLET),
      )?;
      for (user, act) in players {
         let mut line = format!("{}{}", cache::user_name(*user).await, since(act));
         if let Some(state) = act.state.as_ref().or(act.details.as_ref()) {
            line.push_str(&format!(" \u{b7} {state}"));
         }
         build::add(&card, build::text(&line, Lettering::Normal));
      }
      column.put(&card, None);
   }
   if !music.is_empty() {
      let card = build::card(Some("Listening"), Some(PINK))?;
      for (user, act) in &music {
         let song = match (&act.details, &act.state) {
            (Some(title), Some(artist)) => format!("{title} by {artist}"),
            (Some(title), None) => title.clone(),
            _ => act.name.clone(),
         };
         build::add(
            &card,
            build::text(
               &format!(
                  "{} \u{b7} {song} on {}",
                  cache::user_name(*user).await,
                  act.name
               ),
               Lettering::Normal,
            ),
         );
      }
      column.put(&card, None);
   }
   if !other.is_empty() {
      let card = build::card(Some("Watching, streaming and more"), Some(RED))?;
      for (user, act) in &other {
         let what = match act.kind {
            presence::STREAMING => "streaming",
            presence::WATCHING => "watching",
            presence::COMPETING => "competing in",
            _ => "using",
         };
         let mut line = format!(
            "{} \u{b7} {what} {}{}",
            cache::user_name(*user).await,
            act.name,
            since(act)
         );
         if let Some(details) = &act.details {
            line.push_str(&format!(" \u{b7} {details}"));
         }
         build::add(&card, build::text(&line, Lettering::Normal));
      }
      column.put(&card, None);
   }
   let idle = friends
      .iter()
      .filter(|(_, presence)| presence.acts.is_empty())
      .count();
   if idle > 0 {
      build::add(
         &column,
         build::text(
            &format!(
               "{} online without an activity.",
               cache::plural(idle as u64, "friend is", "friends are")
            ),
            Lettering::Quiet,
         ),
      );
   }
   Some(column)
}

async fn refresh() {
   if page::is_open() {
      page::fill(build().await);
   }
}

async fn open() {
   presence::load_friends().await;
   if page::open("What friends are doing", PAGE_ROOT) {
      refresh().await;
   }
}

struct NowPlaying;

#[velacord_sdk::plugin(
   description: "Shows what your friends are doing right now on one page, grouped by game, with what they listen to and for how long, with /nowplaying",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NowPlaying {
   async fn start() -> Result<(), String> {
      options::show(&[opts::button(
         "open",
         "Open what friends are doing",
         "Shows what your friends are playing right now",
      )]);
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in presence::EVENTS {
         match events::listen(HOOK_PRESENCE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share what friends are doing".to_owned());
      }
      let command = commands::add(
         COMMAND,
         "nowplaying",
         "See what your friends are playing right now",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /nowplaying: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      presence::load_friends().await;
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let changed = presence::handle(&payload.name.clone(), payload);
      if changed && page::is_open() && !WAITING.replace(true) {
         app::later(HOOK_REFRESH, 0);
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_REFRESH {
         app::sleep(REFRESH_MS).await;
         WAITING.set(false);
         refresh().await;
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open().await;
      commands::Answer::Nothing
   }

   async fn pressed(key: String) {
      if key == "open" {
         open().await;
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (RELOAD, Touch::Pressed) => {
            refresh().await;
            screen::toast("Updated");
         },
         _ => {},
      }
   }
}
