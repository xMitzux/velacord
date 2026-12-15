use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord::plugin::{
   host::{
      defer,
      now,
      sleep,
   },
   http::{
      Method,
      Request,
      fetch,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   presence::{
      Activity,
      ActivityButton,
      ActivityKind,
      PresenceError,
      clear_activity,
      show_activity,
   },
   ui::toast,
};

const POLL_MS: u32 = 30_000;
const SLICE_MS: u32 = 5_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Poll,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "application",
      title = "Application ID",
      description = "From discord.com/developers/applications. Its name becomes the activity name",
      default = ""
   )]
   application: String,
   #[setting(key = "user", title = "Last.fm username", default = "")]
   user:        String,
   #[setting(
      key = "key",
      title = "Last.fm API key",
      description = "Create one for free at last.fm/api/account/create",
      default = "",
      secret
   )]
   key:         String,
   #[setting(key = "button", title = "Show a button to the song", default = true)]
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
   text.bytes()
      .map(|byte| {
         if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            char::from(byte).to_string()
         } else {
            format!("%{byte:02X}")
         }
      })
      .collect()
}

fn text_of(value: Option<Value>) -> Option<String> {
   value?.text().filter(|text| !text.trim().is_empty())
}

fn playing(body: &[u8]) -> Option<Track> {
   let text = std::str::from_utf8(body).ok()?;
   let root = Value::parse(text)?;
   let track = root.get("recenttracks")?.get("track")?.items().into_iter().next()?;
   let now_playing = track
      .get("@attr")
      .and_then(|attr| attr.get("nowplaying"))
      .and_then(|flag| flag.text())
      .is_some_and(|flag| flag == "true");
   if !now_playing {
      return None;
   }
   let cover = track
      .get("image")
      .map(|images| images.items())
      .unwrap_or_default()
      .into_iter()
      .rev()
      .find_map(|image| text_of(image.get("#text")))
      .filter(|url| url.starts_with("https://"));
   Some(Track {
      name:   text_of(track.get("name"))?,
      artist: track
         .get("artist")
         .and_then(|artist| text_of(artist.get("#text")))
         .unwrap_or_else(|| "Unknown artist".to_owned()),
      album:  track.get("album").and_then(|album| text_of(album.get("#text"))),
      cover,
      url:    text_of(track.get("url")).filter(|url| url.starts_with("https://")),
   })
}

fn complain(text: &str) {
   if !WARNED.replace(true) {
      toast(text);
   }
}

async fn current(options: &Options) -> Result<Option<Track>, ()> {
   let url = format!(
      "https://ws.audioscrobbler.com/2.0/?method=user.getrecenttracks&user={}&api_key={}&format=json&limit=1",
      encoded(options.user.trim()),
      encoded(options.key.trim()),
   );
   let response = fetch(Request {
      method:  Method::Get,
      url,
      headers: Vec::new(),
      body:    None,
   })
   .await
   .map_err(|err| {
      write(Level::Warn, &format!("music-presence: last.fm: {}", String::from(err)));
   })?;
   if response.status == 403 || response.status == 404 {
      complain("Last.fm didn't accept that username or API key");
      return Err(());
   }
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("music-presence: last.fm returned {}", response.status));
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
            vec![ActivityButton {
               label: "Open on Last.fm".to_owned(),
               url,
            }]
         })
         .unwrap_or_default()
   } else {
      Vec::new()
   };
   Activity {
      kind: ActivityKind::Listening,
      details: Some(track.name.clone()),
      state: Some(format!("by {}", track.artist)),
      started_at: Some(SINCE.get()),
      ends_at: None,
      large_image: track.cover.clone(),
      large_text: track.album.clone(),
      small_image: None,
      small_text: None,
      buttons,
   }
}

async fn tick() {
   let options = Options::load();
   let application = options.application.trim().parse::<u64>().ok().filter(|&id| id != 0);
   let (Some(application), false, false) =
      (application, options.user.trim().is_empty(), options.key.trim().is_empty())
   else {
      if SHOWN.take().is_some() {
         clear_activity().await;
      }
      return;
   };
   let Ok(track) = current(&options).await else {
      return;
   };
   let Some(track) = track else {
      if SHOWN.take().is_some() {
         clear_activity().await;
      }
      return;
   };
   if SHOWN.with_borrow(|shown| shown.as_ref() == Some(&track)) {
      return;
   }
   SINCE.set(now());
   match show_activity(application, activity(&track, &options)).await {
      Ok(()) => SHOWN.set(Some(track)),
      Err(err) => {
         write(Level::Warn, &format!("music-presence: {}", err.name()));
         complain(match err {
            PresenceError::BadApplication => "Discord didn't accept that application ID",
            _ => "Couldn't show the song you're listening to",
         });
      },
   }
}

struct MusicPresence;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [http, presence],
   description: "Shows the song you're scrobbling on Last.fm as a listening activity on your profile",
   version: "1.0.1",
   author: "Velacord",
   warning: "Every 30 seconds sends your Last.fm username and API key to Last.fm to ask what you are listening to, and shows that song on your Discord profile",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for MusicPresence {
   async fn init() -> Result<(), String> {
      defer(Hook::Poll.into(), GENERATION.get());
      Ok(())
   }

   async fn deferred(_tag: Hook, id: u64) {
      loop {
         if GENERATION.get() != id {
            return;
         }
         tick().await;
         let mut waited = 0;
         while waited < POLL_MS {
            sleep(SLICE_MS).await;
            waited += SLICE_MS;
            if GENERATION.get() != id {
               return;
            }
         }
      }
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      WARNED.set(false);
      SHOWN.set(None);
      let next = GENERATION.get() + 1;
      GENERATION.set(next);
      defer(Hook::Poll.into(), next);
   }
}
