use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   Tree,
   Trouble,
   app,
   presence::{
      self,
      Activity,
      Doing,
      Link,
   },
   screen,
   web,
};

const POLL_MS: u32 = 30_000;
const SLICE_MS: u32 = 5_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Poll,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "application",
      title = "Application ID",
      about = "From discord.com/developers/applications. Its name becomes the activity name",
      usual = ""
   )]
   application: String,
   #[option(key = "user", title = "Last.fm username", usual = "")]
   user:        String,
   #[option(
      key = "key",
      title = "Last.fm API key",
      about = "Create one for free at last.fm/api/account/create",
      usual = "",
      secret
   )]
   key:         String,
   #[option(key = "button", title = "Show a button to the song", usual = true)]
   button:      bool,
}

#[derive(Clone, PartialEq, Eq)]
struct Track {
   name:   String,
   artist: String,
   album:  Option<String>,
   cover:  Option<String>,
   url:    Option<String>,
}

thread_local! {
   static SHOWN: RefCell<Option<Track>> = const { RefCell::new(None) };
   static SINCE: Flag<u64> = const { Flag::new(0) };
   static GENERATION: Flag<u64> = const { Flag::new(0) };
   static WARNED: Flag<bool> = const { Flag::new(false) };
}

fn encoded(text: &str) -> String {
   text
      .bytes()
      .map(|byte| {
         if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            char::from(byte).to_string()
         } else {
            format!("%{byte:02X}")
         }
      })
      .collect()
}

fn text_of(value: Option<Tree>) -> Option<String> {
   value?.as_text().filter(|text| !text.trim().is_empty())
}

fn playing(body: &[u8]) -> Option<Track> {
   let text = std::str::from_utf8(body).ok()?;
   let root = Tree::parse(text)?;
   let track = root
      .at("recenttracks")?
      .at("track")?
      .items()
      .into_iter()
      .next()?;
   let now_playing = track
      .text("@attr/nowplaying")
      .is_some_and(|flag| flag == "true");
   if !now_playing {
      return None;
   }
   let cover = track
      .list("image")
      .into_iter()
      .rev()
      .find_map(|image| text_of(image.at("#text")))
      .filter(|url| url.starts_with("https://"));
   Some(Track {
      name: text_of(track.at("name"))?,
      artist: track
         .at("artist")
         .and_then(|artist| text_of(artist.at("#text")))
         .unwrap_or_else(|| "Unknown artist".to_owned()),
      album: track
         .at("album")
         .and_then(|album| text_of(album.at("#text"))),
      cover,
      url: text_of(track.at("url")).filter(|url| url.starts_with("https://")),
   })
}

fn complain(text: &str) {
   if !WARNED.replace(true) {
      screen::toast(text);
   }
}

async fn current(options: &Options) -> Result<Option<Track>, ()> {
   let url = format!(
      "https://ws.audioscrobbler.com/2.0/?method=user.getrecenttracks&user={}&api_key={}&format=json&limit=1",
      encoded(options.user.trim()),
      encoded(options.key.trim()),
   );
   let response = web::fetch(web::Request {
      method: web::Method::Get,
      url,
      headers: Vec::new(),
      body: None,
   })
   .await
   .map_err(|err| {
      app::warn(&format!("music-presence: last.fm: {}", String::from(err)));
   })?;
   if response.status == 403 || response.status == 404 {
      complain("Last.fm didn't accept that username or API key");
      return Err(());
   }
   if !(200..300).contains(&response.status) {
      app::warn(&format!(
         "music-presence: last.fm returned {}",
         response.status
      ));
      return Err(());
   }
   Ok(playing(&response.body))
}

fn activity(track: &Track, options: &Options) -> Activity {
   let buttons = if options.button {
      track
         .url
         .clone()
         .map(|url| {
            vec![Link {
               label: "Open on Last.fm".to_owned(),
               url,
            }]
         })
         .unwrap_or_default()
   } else {
      Vec::new()
   };
   Activity {
      doing:   Doing::Listening,
      details: Some(track.name.clone()),
      state:   Some(format!("by {}", track.artist)),
      since:   Some(SINCE.get()),
      until:   None,
      picture: track
         .cover
         .clone()
         .map(|picture| (picture, track.album.clone())),
      badge:   None,
      links:   buttons,
   }
}

async fn tick() {
   let options = Options::load();
   let application = options
      .application
      .trim()
      .parse::<u64>()
      .ok()
      .filter(|&id| id != 0);
   let (Some(application), false, false) = (
      application,
      options.user.trim().is_empty(),
      options.key.trim().is_empty(),
   ) else {
      if SHOWN.take().is_some() {
         presence::clear().await;
      }
      return;
   };
   let Ok(track) = current(&options).await else {
      return;
   };
   let Some(track) = track else {
      if SHOWN.take().is_some() {
         presence::clear().await;
      }
      return;
   };
   if SHOWN.with_borrow(|shown| shown.as_ref() == Some(&track)) {
      return;
   }
   SINCE.set(app::clock());
   match presence::show(application, activity(&track, &options)).await {
      Ok(()) => SHOWN.set(Some(track)),
      Err(err) => {
         app::warn(&format!("music-presence: {}", err.name()));
         complain(match err {
            Trouble::Invalid => "Discord didn't accept that application ID",
            _ => "Couldn't show the song you're listening to",
         });
      },
   }
}

struct MusicPresence;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Shows the song you're scrobbling on Last.fm as a listening activity on your profile",
   version: "1.0.1",
   author: "Velacord",
   warning: "Every 30 seconds sends your Last.fm username and API key to Last.fm to ask what you are listening to, and shows that song on your Discord profile",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for MusicPresence {
   async fn start() -> Result<(), String> {
      app::later(Hook::Poll, GENERATION.get());
      Ok(())
   }

   async fn later(_tag: Hook, id: u64) {
      loop {
         if GENERATION.get() != id {
            return;
         }
         tick().await;
         let mut waited = 0;
         while waited < POLL_MS {
            app::sleep(SLICE_MS).await;
            waited += SLICE_MS;
            if GENERATION.get() != id {
               return;
            }
         }
      }
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      WARNED.set(false);
      SHOWN.set(None);
      let next = GENERATION.get() + 1;
      GENERATION.set(next);
      app::later(Hook::Poll, next);
   }
}
