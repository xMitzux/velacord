mod cache;
mod clock;
mod kit;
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

use exports::velacord::plugin::{
   commands_handler::Outcome,
   ui_handler::Event,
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
   host::{
      defer,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   settings::define,
   types::Place,
   ui::{
      ButtonStyle,
      Node,
      Space,
      TextStyle,
      toast,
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
   hooks:   Vec<Subscription>,
   command: Option<Command>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static WAITING: Flag<bool> = const { Flag::new(false) };
}

fn since(act: &presence::Act) -> String {
   match act.started {
      Some(started) if started <= now() => format!(" \u{b7} for {}", clock::span(now() - started)),
      _ => String::new(),
   }
}

async fn build() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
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
            presence::PLAYING => games.entry(act.name.clone()).or_default().push((*user, act.clone())),
            presence::LISTENING => music.push((*user, act.clone())),
            _ => other.push((*user, act.clone())),
         }
      }
   }
   let mut games = games.into_iter().collect::<Vec<_>>();
   games.sort_by_key(|(name, players)| (std::cmp::Reverse(players.len()), name.to_lowercase()));
   let playing = games.iter().map(|(_, players)| players.len()).sum::<usize>();
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(&tiles, kit::stat("Friends online", &friends.len().to_string(), None, Some(GREEN)));
   kit::add(&tiles, kit::stat("Playing", &playing.to_string(), None, Some(VIOLET)));
   kit::add(&tiles, kit::stat("Listening", &music.len().to_string(), None, Some(PINK)));
   match games.first() {
      Some((name, players)) if players.len() > 1 => {
         kit::add(
            &tiles,
            kit::stat("Most played now", name, Some(&format!("{} friends", players.len())), Some(BLUE)),
         );
      },
      _ => {},
   }
   column.insert(&tiles, None);
   kit::add(&column, kit::button(RELOAD, "Refresh", ButtonStyle::Ghost));
   if friends.is_empty() {
      kit::add(
         &column,
         kit::text(
            if presence::seeded() {
               "None of your friends is online right now."
            } else {
               "Still learning what your friends are doing. This fills in a few seconds after Discord connects."
            },
            TextStyle::Muted,
         ),
      );
      return Some(column);
   }
   for (game, players) in &games {
      let card = kit::card(Some(&format!("{game} \u{b7} {}", players.len())), Some(VIOLET))?;
      for (user, act) in players {
         let mut line = format!("{}{}", cache::user_name(*user).await, since(act));
         if let Some(state) = act.state.as_ref().or(act.details.as_ref()) {
            line.push_str(&format!(" \u{b7} {state}"));
         }
         kit::add(&card, kit::text(&line, TextStyle::Body));
      }
      column.insert(&card, None);
   }
   if !music.is_empty() {
      let card = kit::card(Some("Listening"), Some(PINK))?;
      for (user, act) in &music {
         let song = match (&act.details, &act.state) {
            (Some(title), Some(artist)) => format!("{title} by {artist}"),
            (Some(title), None) => title.clone(),
            _ => act.name.clone(),
         };
         kit::add(
            &card,
            kit::text(&format!("{} \u{b7} {song} on {}", cache::user_name(*user).await, act.name), TextStyle::Body),
         );
      }
      column.insert(&card, None);
   }
   if !other.is_empty() {
      let card = kit::card(Some("Watching, streaming and more"), Some(RED))?;
      for (user, act) in &other {
         let what = match act.kind {
            presence::STREAMING => "streaming",
            presence::WATCHING => "watching",
            presence::COMPETING => "competing in",
            _ => "using",
         };
         let mut line = format!("{} \u{b7} {what} {}{}", cache::user_name(*user).await, act.name, since(act));
         if let Some(details) = &act.details {
            line.push_str(&format!(" \u{b7} {details}"));
         }
         kit::add(&card, kit::text(&line, TextStyle::Body));
      }
      column.insert(&card, None);
   }
   let idle = friends.iter().filter(|(_, presence)| presence.acts.is_empty()).count();
   if idle > 0 {
      kit::add(
         &column,
         kit::text(
            &format!("{} online without an activity.", cache::plural(idle as u64, "friend is", "friends are")),
            TextStyle::Muted,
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
   grants: [gateway],
   description: "Shows what your friends are doing right now on one page, grouped by game, with what they listen to and for how long, with /nowplaying",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NowPlaying {
   async fn init() -> Result<(), String> {
      define(&[opts::button("open", "Open what friends are doing", "Shows what your friends are playing right now")]);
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
      let command = register(COMMAND, "nowplaying", "See what your friends are playing right now", None)
         .inspect_err(|err| write(Level::Info, &format!("no /nowplaying: {err:?}")))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      presence::load_friends().await;
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let seen = presence::handle(&payload.event(), &payload.json());
      if !seen.is_empty() && page::is_open() && !WAITING.replace(true) {
         defer(HOOK_REFRESH, 0);
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_REFRESH {
         sleep(REFRESH_MS).await;
         WAITING.set(false);
         refresh().await;
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open().await;
      Outcome::None
   }

   async fn setting_pressed(key: String) {
      if key == "open" {
         open().await;
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => page::close(),
         (RELOAD, Event::Press) => {
            refresh().await;
            toast("Updated");
         },
         _ => {},
      }
   }
}
