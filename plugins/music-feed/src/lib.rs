use std::collections::HashMap;

use velacord_sdk::{
   Spot,
   ToJson as _,
   app,
   build,
   clock,
   commands,
   commands::{
      Call,
      Slash,
   },
   events,
   events::Heard,
   friends,
   names,
   options,
   options::OptionRow,
   page,
   screen,
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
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
   shown: Vec<String>,
}

velacord_sdk::memory! {
   STATE: State;
   SONGS: Option<Vec<Song>>;
   SAVING: Cell<bool>;
}

fn with_songs<R>(work: impl FnOnce(&mut Vec<Song>) -> R) -> R {
   SONGS.with_borrow_mut(|songs| {
      let list = songs.get_or_insert_with(|| store::load::<Vec<Song>>(KEY).unwrap_or_default());
      work(list)
   })
}

fn write_shortly() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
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
   if let Err(err) = store::write(KEY, &json) {
      app::warn(&format!("saving the music feed: {}", err.name()));
   }
}

async fn on_seen(seen: friends::Seen) {
   if !friends::is_friend(seen.user) {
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
   let name = names::person(seen.user).await;
   with_songs(|songs| {
      songs.push(Song {
         user: seen.user,
         name,
         title,
         artist,
         app: act.name.clone(),
         at: app::clock(),
      });
   });
   write_shortly();
}

fn song_words(title: &str, artist: &str) -> String {
   if artist.is_empty() {
      title.to_owned()
   } else {
      format!("{title} by {artist}")
   }
}

fn build() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let songs = with_songs(|songs| songs.clone());
   let at = app::clock();
   let mut shown = Vec::new();
   let now_card = build::card(Some("Listening right now"), Some(GREEN))?;
   let mut anyone = false;
   for (user, presence) in friends::everyone() {
      if !friends::is_friend(user) {
         continue;
      }
      if let Some(act) = presence.listening()
         && let Some(title) = &act.details
      {
         anyone = true;
         let artist = act.state.clone().unwrap_or_default();
         let name = names::known(user).unwrap_or_else(|| "A friend".to_owned());
         build::add(
            &now_card,
            build::text(
               &format!("{name} \u{b7} {}", song_words(title, &artist)),
               Lettering::Normal,
            ),
         );
      }
   }
   if !anyone {
      build::add(
         &now_card,
         build::text(
            "None of your friends is listening to music right now.",
            Lettering::Quiet,
         ),
      );
   }
   column.put(&now_card, None);
   let mut artists: HashMap<String, (u64, Vec<String>)> = HashMap::new();
   for song in songs
      .iter()
      .filter(|song| at.saturating_sub(song.at) < WEEK_MS && !song.artist.is_empty())
   {
      let entry = artists.entry(song.artist.clone()).or_default();
      entry.0 += 1;
      if !entry.1.contains(&song.name) {
         entry.1.push(song.name.clone());
      }
   }
   let mut artists = artists.into_iter().collect::<Vec<_>>();
   artists.sort_by_key(|(_, (count, _))| std::cmp::Reverse(*count));
   if !artists.is_empty() {
      let card = build::card(
         Some("Top artists among your friends this week"),
         Some(VIOLET),
      )?;
      for (artist, (count, people)) in artists.iter().take(8) {
         build::add(
            &card,
            build::text(
               &format!(
                  "{artist} \u{b7} {} \u{b7} {}",
                  wording::count(*count, "song", "songs"),
                  people.join(", ")
               ),
               Lettering::Normal,
            ),
         );
      }
      column.put(&card, None);
   }
   let card = build::card(Some("Recently played"), Some(PINK))?;
   if songs.is_empty() {
      build::add(
         &card,
         build::text(
            "No songs yet. What your friends listen to shows up here while your Discord is open.",
            Lettering::Quiet,
         ),
      );
   }
   for (index, song) in (0u32..).zip(songs.iter().rev().take(SHOWN)) {
      let line = build::row(0, Gap::Small)?;
      build::add(
         &line,
         build::text(
            &format!(
               "{} \u{b7} {} \u{b7} {}",
               clock::short_ago(song.at),
               song.name,
               song_words(&song.title, &song.artist)
            ),
            Lettering::Normal,
         ),
      );
      build::add(
         &line,
         build::button(COPY_ROWS + index, "Copy song name", ButtonLook::Bare),
      );
      card.put(&line, None);
      shown.push(song_words(&song.title, &song.artist));
   }
   column.put(&card, None);
   STATE.with_borrow_mut(|state| state.shown = shown);
   build::add(
      &column,
      build::button(WIPE, "Delete the music feed", ButtonLook::Danger),
   );
   Some(column)
}

fn open() {
   if page::open("Music feed", PAGE_ROOT) {
      page::fill(build());
   }
}

struct MusicFeed;

#[velacord_sdk::plugin(
   description: "Shows what your friends listen to right now and which songs and artists they played lately, with /musicfeed",
   version: "1.0.3",
   author: "Velacord",
   warning: "Saves the last 400 songs your friends listened to on this PC",
   enabled: false,
)]
impl Plugin for MusicFeed {
   async fn start() -> Result<(), String> {
      options::show(&[OptionRow::button([
         "open",
         "Open the music feed",
         "Shows what your friends listen to",
      ])]);
      if !events::watch(friends::EVENTS.map(|event| (HOOK_PRESENCE, event))) {
         return Err("This Discord version doesn't share what friends listen to".to_owned());
      }
      Slash::new("musicfeed", "See what your friends listen to").offer(COMMAND);
      friends::load().await;
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      for seen in friends::handle(&payload.name, payload) {
         on_seen(seen).await;
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn pressed(key: String) {
      if key == "open" {
         open();
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (WIPE, Touch::Pressed) => {
            with_songs(Vec::clear);
            save_now();
            screen::toast("Music feed deleted");
            page::fill(build());
         },
         (tag, Touch::Pressed) if tag >= COPY_ROWS => {
            let picked =
               STATE.with_borrow(|state| state.shown.get((tag - COPY_ROWS) as usize).cloned());
            if let Some(song) = picked {
               screen::copy(&song);
               screen::toast("Copied the song name");
            }
         },
         _ => {},
      }
   }

   async fn account(_user: u64) {
      friends::switched().await;
   }
}
