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
   collections::HashMap,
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
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Node,
      Space,
      TextStyle,
      copy,
      toast,
   },
};

const HOOK_PRESENCE: u32 = 1;
const HOOK_SAVE: u32 = 2;
const COMMAND: u32 = 3;
const PAGE_ROOT: u32 = 10;
const WIPE: u32 = 11;
const COPY_ROWS: u32 = 1000;
const KEY: &str = "songs";
const KEEP: usize = 400;
const SHOWN: usize = 40;
const SAVE_DELAY_MS: u32 = 20_000;
const WEEK_MS: u64 = 7 * 86_400_000;
const PINK: u32 = 0xEB_459E;
const GREEN: u32 = 0x57_F287;
const VIOLET: u32 = 0x7C_5CF6;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Song {
   user:   u64,
   name:   String,
   title:  String,
   artist: String,
   app:    String,
   at:     u64,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   command: Option<Command>,
   shown:   Vec<String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SONGS: RefCell<Option<Vec<Song>>> = const { RefCell::new(None) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
}

fn with_songs<R>(work: impl FnOnce(&mut Vec<Song>) -> R) -> R {
   SONGS.with_borrow_mut(|songs| {
      let list = songs.get_or_insert_with(|| {
         storage::get(KEY)
            .and_then(|text| Vec::<Song>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = with_songs(|songs| {
      if songs.len() > KEEP {
         let extra = songs.len() - KEEP;
         songs.drain(..extra);
      }
      songs.to_json()
   });
   if let Err(err) = storage::set(KEY, &json) {
      write(Level::Warn, &format!("saving the music feed: {}", err.name()));
   }
}

async fn on_seen(seen: presence::Seen) {
   if !presence::is_friend(seen.user) {
      return;
   }
   let Some(act) = seen.after.listening().cloned() else {
      return;
   };
   let Some(title) = act.details.clone() else {
      return;
   };
   let artist = act.state.clone().unwrap_or_default();
   let repeat = with_songs(|songs| {
      songs
         .iter()
         .rev()
         .find(|song| song.user == seen.user)
         .is_some_and(|song| song.title == title && song.artist == artist)
   });
   if repeat {
      return;
   }
   let name = cache::user_name(seen.user).await;
   with_songs(|songs| {
      songs.push(Song {
         user: seen.user,
         name,
         title,
         artist,
         app: act.name.clone(),
         at: now(),
      });
   });
   save_soon();
}

fn song_words(title: &str, artist: &str) -> String {
   if artist.is_empty() {
      title.to_owned()
   } else {
      format!("{title} by {artist}")
   }
}

fn build() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let songs = with_songs(|songs| songs.clone());
   let at = now();
   let mut shown = Vec::new();
   let now_card = kit::card(Some("Listening right now"), Some(GREEN))?;
   let mut anyone = false;
   for (user, presence) in presence::everyone() {
      if !presence::is_friend(user) {
         continue;
      }
      if let Some(act) = presence.listening()
         && let Some(title) = &act.details
      {
         anyone = true;
         let artist = act.state.clone().unwrap_or_default();
         let name = cache::known_user(user).unwrap_or_else(|| "A friend".to_owned());
         kit::add(
            &now_card,
            kit::text(&format!("{name} \u{b7} {}", song_words(title, &artist)), TextStyle::Body),
         );
      }
   }
   if !anyone {
      kit::add(&now_card, kit::text("None of your friends is listening to music right now.", TextStyle::Muted));
   }
   column.insert(&now_card, None);
   let mut artists: HashMap<String, (u64, Vec<String>)> = HashMap::new();
   for song in songs.iter().filter(|song| at.saturating_sub(song.at) < WEEK_MS && !song.artist.is_empty()) {
      let entry = artists.entry(song.artist.clone()).or_default();
      entry.0 += 1;
      if !entry.1.contains(&song.name) {
         entry.1.push(song.name.clone());
      }
   }
   let mut artists = artists.into_iter().collect::<Vec<_>>();
   artists.sort_by_key(|(_, (count, _))| std::cmp::Reverse(*count));
   if !artists.is_empty() {
      let card = kit::card(Some("Top artists among your friends this week"), Some(VIOLET))?;
      for (artist, (count, people)) in artists.iter().take(8) {
         kit::add(
            &card,
            kit::text(
               &format!("{artist} \u{b7} {} \u{b7} {}", cache::plural(*count, "song", "songs"), people.join(", ")),
               TextStyle::Body,
            ),
         );
      }
      column.insert(&card, None);
   }
   let card = kit::card(Some("Recently played"), Some(PINK))?;
   if songs.is_empty() {
      kit::add(
         &card,
         kit::text("No songs yet. What your friends listen to shows up here while your Discord is open.", TextStyle::Muted),
      );
   }
   for (index, song) in (0u32..).zip(songs.iter().rev().take(SHOWN)) {
      let line = kit::row(0, Space::Sm)?;
      kit::add(
         &line,
         kit::text(
            &format!("{} \u{b7} {} \u{b7} {}", clock::ago(song.at), song.name, song_words(&song.title, &song.artist)),
            TextStyle::Body,
         ),
      );
      kit::add(&line, kit::button(COPY_ROWS + index, "Copy song name", ButtonStyle::Ghost));
      card.insert(&line, None);
      shown.push(song_words(&song.title, &song.artist));
   }
   column.insert(&card, None);
   STATE.with_borrow_mut(|state| state.shown = shown);
   kit::add(&column, kit::button(WIPE, "Delete the music feed", ButtonStyle::Danger));
   Some(column)
}

fn open() {
   if page::open("Music feed", PAGE_ROOT) {
      page::fill(build());
   }
}

struct MusicFeed;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Shows what your friends listen to right now and which songs and artists they played lately, with /musicfeed",
   version: "1.0.1",
   author: "Velacord",
   warning: "Saves the last 400 songs your friends listened to on this PC",
   enabled: false,
)]
impl Plugin for MusicFeed {
   async fn init() -> Result<(), String> {
      define(&[opts::button("open", "Open the music feed", "Shows what your friends listen to")]);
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
         return Err("This Discord version doesn't share what friends listen to".to_owned());
      }
      let command = register(COMMAND, "musicfeed", "See what your friends listen to", None)
         .inspect_err(|err| write(Level::Info, &format!("no /musicfeed: {err:?}")))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      presence::load_friends().await;
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      for seen in presence::handle(&payload.event(), &payload.json()) {
         on_seen(seen).await;
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn setting_pressed(key: String) {
      if key == "open" {
         open();
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => page::close(),
         (WIPE, Event::Press) => {
            with_songs(Vec::clear);
            save_now();
            toast("Music feed deleted");
            page::fill(build());
         },
         (tag, Event::Press) if tag >= COPY_ROWS => {
            let picked = STATE.with_borrow(|state| state.shown.get((tag - COPY_ROWS) as usize).cloned());
            if let Some(song) = picked {
               copy(&song);
               toast("Copied the song name");
            }
         },
         _ => {},
      }
   }
}
