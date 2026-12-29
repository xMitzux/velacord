use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   app::{
      self,
      Level,
   },
   data::Kind,
   rest,
   screen::{
      self,
      Panel,
      PanelBar,
      PanelButton,
      UserPanel,
   },
   view::Touch,
   web,
};

const API: &str = "https://api.spotify.com/v1/me/player";
const REFRESH_MS: u64 = 5_000;
const IDLE_MS: u32 = 15_000;
const NO_ACCOUNT_MS: u32 = 120_000;
const TROUBLE_MS: u64 = 30_000;
const TROUBLE_MAX_MS: u64 = 10 * 60_000;

const PREVIOUS_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M6 5h2.5v14H6zM19 5v14l-9.5-7z"/></svg>"##;
const NEXT_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M15.5 5H18v14h-2.5zM5 5v14l9.5-7z"/></svg>"##;
const PLAY_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M7 4.5v15L19.5 12z"/></svg>"##;
const PAUSE_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M6 5h4v14H6zM14 5h4v14h-4z"/></svg>"##;
const SHUFFLE_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M3 16h3.2l7.6-9H17V4l4.5 4-4.5 4V9h-2.3l-7.6 9H3zM3 6h4.1l2.6 3.1-1.3 1.6L6.2 8H3zM12.9 14.4l1.3-1.6 1.6 1.9H17v-3l4.5 4-4.5 4v-3h-2.1z"/></svg>"##;
const REPEAT_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M7 6h10V3l4 4-4 4V8H7v4H5V8a2 2 0 0 1 2-2zM17 18H7v3l-4-4 4-4v3h10v-4h2v4a2 2 0 0 1-2 2z"/></svg>"##;
const REPEAT_ONE_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M7 6h10V3l4 4-4 4V8H7v4H5V8a2 2 0 0 1 2-2zM17 18H7v3l-4-4 4-4v3h10v-4h2v4a2 2 0 0 1-2 2zM11.2 10.2l1.8-.9h1v5.4h-1.6v-3.4l-1.2.6z"/></svg>"##;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Poll,
   Previous,
   PlayPause,
   Next,
   Shuffle,
   Repeat,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Repeat {
   Off,
   All,
   One,
}

impl Repeat {
   fn parse(text: &str) -> Self {
      match text {
         "context" => Self::All,
         "track" => Self::One,
         _ => Self::Off,
      }
   }

   const fn next(self) -> Self {
      match self {
         Self::Off => Self::All,
         Self::All => Self::One,
         Self::One => Self::Off,
      }
   }

   const fn query(self) -> &'static str {
      match self {
         Self::Off => "off",
         Self::All => "context",
         Self::One => "track",
      }
   }
}

#[derive(Clone)]
struct Track {
   title:    String,
   artists:  String,
   image:    Option<String>,
   duration: u64,
   progress: u64,
   playing:  bool,
   shuffle:  bool,
   repeat:   Repeat,
   read_at:  u64,
}

impl Track {
   fn position(&self, at: u64) -> u64 {
      let moved = if self.playing {
         at.saturating_sub(self.read_at)
      } else {
         0
      };
      (self.progress + moved).min(self.duration)
   }

   fn same_song(&self, other: &Self) -> bool {
      self.title == other.title && self.artists == other.artists && self.duration == other.duration
   }
}

const HOLD_MS: u64 = 2500;
const SKIP_WAITS_MS: [u32; 8] = [150, 200, 250, 300, 400, 600, 900, 1200];
const RESTARTED_MS: u64 = 1500;

#[derive(Default)]
struct State {
   held_until: u64,
   panel:      Option<UserPanel>,
   account:    Option<u64>,
   token:      Option<String>,
   refused:    Option<String>,
   track:      Option<Track>,
   wake:       u64,
   said:       String,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

enum Fetched {
   Playing(Track),
   Nothing,
   Expired,
   Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
   Done,
   NoAccount,
   Trouble,
}

fn clock(ms: u64) -> String {
   let seconds = ms / 1000;
   format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn button(tag: Hook, label: &str, svg: &str, active: bool) -> PanelButton {
   PanelButton {
      tag: tag.into(),
      label: label.to_owned(),
      icon: Some(Icon::Drawn(svg.to_owned())),
      active,
   }
}

fn panel_for(track: &Track, at: u64) -> Panel {
   let position = track.position(at);
   #[expect(clippy::cast_precision_loss, reason = "song lengths fit easily")]
   let value = if track.duration == 0 {
      0.0
   } else {
      position as f32 / track.duration as f32
   };
   let repeat_label = match track.repeat {
      Repeat::Off => "Repeat: off",
      Repeat::All => "Repeat: all songs",
      Repeat::One => "Repeat: this song",
   };
   Panel {
      picture:  track.image.clone(),
      title:    track.title.clone(),
      subtitle: track.artists.clone(),
      bar:      Some(PanelBar {
         done:  value,
         left:  clock(position),
         right: clock(track.duration),
      }),
      buttons:  vec![
         button(
            Hook::Shuffle,
            if track.shuffle {
               "Shuffle: on"
            } else {
               "Shuffle: off"
            },
            SHUFFLE_ICON,
            track.shuffle,
         ),
         button(Hook::Previous, "Previous song", PREVIOUS_ICON, false),
         if track.playing {
            button(Hook::PlayPause, "Pause", PAUSE_ICON, false)
         } else {
            button(Hook::PlayPause, "Play", PLAY_ICON, false)
         },
         button(Hook::Next, "Next song", NEXT_ICON, false),
         button(
            Hook::Repeat,
            repeat_label,
            if track.repeat == Repeat::One {
               REPEAT_ONE_ICON
            } else {
               REPEAT_ICON
            },
            track.repeat != Repeat::Off,
         ),
      ],
   }
}

fn draw() {
   STATE.with_borrow(|state| {
      let Some(panel) = &state.panel else {
         return;
      };
      match &state.track {
         Some(track) => panel.show(Some(&panel_for(track, app::clock()))),
         None => panel.show(None),
      }
   });
}

fn note(text: String) {
   let new = STATE.with_borrow_mut(|state| {
      let new = state.said != text;
      state.said.clone_from(&text);
      new
   });
   if new {
      app::note(&text);
   }
}

fn text_of(value: Option<Tree>) -> Option<String> {
   value.and_then(|value| value.as_text())
}

async fn discord_json(path: &str) -> Option<Tree> {
   let response = rest::get(path.to_owned()).await.ok()?;
   if !(200..300).contains(&response.status) {
      note(format!(
         "Discord answered {} for the Spotify connection",
         response.status
      ));
      return None;
   }
   response.body.tree()
}

async fn fresh_token(refused: Option<&str>) -> Option<String> {
   let connections = discord_json("/users/@me/connections").await?;
   let spotify = connections
      .items()
      .into_iter()
      .find(|connection| text_of(connection.at("type")).as_deref() == Some("spotify"))?;
   if let Some(token) = text_of(spotify.at("access_token"))
      .filter(|token| !token.is_empty() && Some(token.as_str()) != refused)
   {
      return Some(token);
   }
   let id = text_of(spotify.at("id"))?;
   let answer = discord_json(&format!("/users/@me/connections/spotify/{id}/access-token")).await?;
   text_of(answer.at("access_token"))
}

fn refuse(token: String) {
   STATE.with_borrow_mut(|state| {
      state.token = None;
      state.refused = Some(token);
   });
}

async fn token() -> Option<String> {
   let account = app::me();
   STATE.with_borrow_mut(|state| {
      if state.account != account {
         state.account = account;
         state.token = None;
         state.refused = None;
         state.track = None;
      }
   });
   if let Some(token) = STATE.with_borrow(|state| state.token.clone()) {
      return Some(token);
   }
   let refused = STATE.with_borrow(|state| state.refused.clone());
   let token = fresh_token(refused.as_deref()).await?;
   if app::me() != account {
      return None;
   }
   STATE.with_borrow_mut(|state| state.token = Some(token.clone()));
   Some(token)
}

async fn spotify(method: web::Method, path: &str, token: &str) -> Option<u16> {
   let response = web::fetch(web::Request {
      method,
      url: format!("{API}{path}"),
      headers: vec![("Authorization".to_owned(), format!("Bearer {token}"))],
      body: (!matches!(method, web::Method::Get)).then(Vec::new),
   })
   .await
   .ok()?;
   Some(response.status)
}

fn track_from(json: &Tree, at: u64) -> Option<Track> {
   let item = json
      .at("item")
      .filter(|item| item.sort() != Kind::Nothing)?;
   let artists = item
      .at("artists")
      .map(|artists| {
         artists
            .items()
            .into_iter()
            .filter_map(|artist| text_of(artist.at("name")))
            .collect::<Vec<_>>()
            .join(", ")
      })
      .or_else(|| text_of(item.at("show").and_then(|show| show.at("name"))))
      .unwrap_or_default();
   let images = item
      .at("album")
      .and_then(|album| album.at("images"))
      .or_else(|| item.at("images"))
      .map(|images| images.items())
      .unwrap_or_default();
   let image = images
      .iter()
      .rev()
      .find(|image| image.id("width").is_some_and(|width| width >= 64))
      .or_else(|| images.first())
      .and_then(|image| text_of(image.at("url")));
   Some(Track {
      title: text_of(item.at("name")).unwrap_or_else(|| "Unknown song".to_owned()),
      artists,
      image,
      duration: item.id("duration_ms").unwrap_or(0),
      progress: json.id("progress_ms").unwrap_or(0),
      playing: json.truth("is_playing").unwrap_or(false),
      shuffle: json.truth("shuffle_state").unwrap_or(false),
      repeat: Repeat::parse(&text_of(json.at("repeat_state")).unwrap_or_default()),
      read_at: at,
   })
}

async fn read_player(token: &str) -> Fetched {
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
      url:     API.to_owned(),
      headers: vec![("Authorization".to_owned(), format!("Bearer {token}"))],
      body:    None,
   })
   .await;
   let Ok(response) = response else {
      note("could not reach Spotify".to_owned());
      return Fetched::Failed;
   };
   note(format!("Spotify answered {}", response.status));
   match response.status {
      204 => Fetched::Nothing,
      401 => Fetched::Expired,
      200 => {
         let body = String::from_utf8_lossy(&response.body);
         Tree::parse(&body)
            .and_then(|json| track_from(&json, app::clock()))
            .map_or(Fetched::Nothing, Fetched::Playing)
      },
      _ => Fetched::Failed,
   }
}

async fn refresh() -> Read {
   for _ in 0..2 {
      let Some(token) = token().await else {
         note("no Spotify account to read from".to_owned());
         STATE.with_borrow_mut(|state| state.track = None);
         draw();
         return Read::NoAccount;
      };
      match read_player(&token).await {
         Fetched::Playing(track) => {
            STATE.with_borrow_mut(|state| {
               let mut track = track;
               if app::clock() < state.held_until
                  && let Some(shown) = &state.track
                  && shown.title == track.title
               {
                  if track.playing != shown.playing {
                     track.progress = shown.position(app::clock());
                     track.read_at = app::clock();
                  }
                  track.playing = shown.playing;
                  track.shuffle = shown.shuffle;
                  track.repeat = shown.repeat;
               }
               state.track = Some(track);
            });
            draw();
            return Read::Done;
         },
         Fetched::Nothing => {
            STATE.with_borrow_mut(|state| state.track = None);
            draw();
            return Read::Done;
         },
         Fetched::Expired => refuse(token),
         Fetched::Failed => return Read::Trouble,
      }
   }
   Read::Trouble
}

async fn poll() {
   let mut trouble = 0;
   loop {
      match refresh().await {
         Read::Done => trouble = 0,
         Read::NoAccount => {
            app::sleep(NO_ACCOUNT_MS).await;
            continue;
         },
         Read::Trouble => {
            trouble = if trouble == 0 {
               TROUBLE_MS
            } else {
               (trouble * 2).min(TROUBLE_MAX_MS)
            };
            note(format!("trying again in {} seconds", trouble / 1000));
         },
      }
      let playing =
         STATE.with_borrow(|state| state.track.as_ref().is_some_and(|track| track.playing));
      if !playing {
         let woke = STATE.with_borrow(|state| state.wake);
         let mut waited = 0;
         while waited < IDLE_MS.max(trouble as u32) && STATE.with_borrow(|state| state.wake) == woke
         {
            app::sleep(1000).await;
            waited += 1000;
         }
         continue;
      }
      let started = app::clock();
      let woke = STATE.with_borrow(|state| state.wake);
      while app::clock().saturating_sub(started) < REFRESH_MS.max(trouble)
         && STATE.with_borrow(|state| state.wake) == woke
      {
         app::sleep(1000).await;
         let ended = STATE.with_borrow(|state| {
            state.track.as_ref().is_some_and(|track| {
               track.duration > 0 && track.position(app::clock()) >= track.duration
            })
         });
         if ended && trouble == 0 {
            break;
         }
         draw();
      }
   }
}

fn nudge() {
   STATE.with_borrow_mut(|state| state.wake = state.wake.wrapping_add(1));
}

fn wanted(tag: Hook, track: &Track) -> (web::Method, String, String) {
   match tag {
      Hook::Previous => {
         (
            web::Method::Post,
            "/previous".to_owned(),
            "Went back to the previous song".to_owned(),
         )
      },
      Hook::Next => {
         (
            web::Method::Post,
            "/next".to_owned(),
            "Skipped to the next song".to_owned(),
         )
      },
      Hook::PlayPause if track.playing => {
         (web::Method::Put, "/pause".to_owned(), "Paused".to_owned())
      },
      Hook::PlayPause => (web::Method::Put, "/play".to_owned(), "Playing".to_owned()),
      Hook::Shuffle => {
         let on = !track.shuffle;
         (
            web::Method::Put,
            format!("/shuffle?state={on}"),
            if on { "Shuffle on" } else { "Shuffle off" }.to_owned(),
         )
      },
      Hook::Repeat | Hook::Poll => {
         let next = track.repeat.next();
         let said = match next {
            Repeat::Off => "Repeat off",
            Repeat::All => "Repeating all songs",
            Repeat::One => "Repeating this song",
         };
         (
            web::Method::Put,
            format!("/repeat?state={}", next.query()),
            said.to_owned(),
         )
      },
   }
}

async fn show_skipped(before: &Track) {
   for wait in SKIP_WAITS_MS {
      app::sleep(wait).await;
      let Some(token) = STATE.with_borrow(|state| state.token.clone()) else {
         return;
      };
      let Fetched::Playing(track) = read_player(&token).await else {
         continue;
      };
      let restarted = track.progress + RESTARTED_MS < before.position(app::clock());
      if !track.same_song(before) || restarted {
         STATE.with_borrow_mut(|state| {
            state.held_until = 0;
            state.track = Some(track);
         });
         draw();
         nudge();
         return;
      }
   }
   nudge();
}

async fn press(tag: Hook) {
   let Some(track) = STATE.with_borrow(|state| state.track.clone()) else {
      screen::toast("Nothing is playing on Spotify");
      return;
   };
   let (method, path, _done) = wanted(tag, &track);
   let at = app::clock();
   STATE.with_borrow_mut(|state| {
      let Some(shown) = state.track.as_mut() else {
         return;
      };
      match tag {
         Hook::PlayPause => {
            shown.progress = shown.position(at);
            shown.read_at = at;
            shown.playing = !shown.playing;
         },
         Hook::Shuffle => shown.shuffle = !shown.shuffle,
         Hook::Repeat => shown.repeat = shown.repeat.next(),
         _ => {},
      }
   });
   STATE.with_borrow_mut(|state| state.held_until = at + HOLD_MS);
   draw();
   let mut status = None;
   for _ in 0..2 {
      let Some(token) = token().await else {
         STATE.with_borrow_mut(|state| {
            state.held_until = 0;
            state.track = Some(track.clone());
         });
         draw();
         screen::toast(
            "Could not reach your Spotify account. Check that it is connected to Discord",
         );
         return;
      };
      status = spotify(method, &path, &token).await;
      if status == Some(401) {
         refuse(token);
         continue;
      }
      break;
   }
   match status {
      Some(200..=299) if matches!(tag, Hook::Next | Hook::Previous) => show_skipped(&track).await,
      Some(200..=299) => {
         app::sleep(HOLD_MS as u32).await;
         nudge();
         refresh().await;
      },
      _ => {
         STATE.with_borrow_mut(|state| {
            state.held_until = 0;
            state.track = Some(track.clone());
         });
         draw();
         failed(status);
      },
   }
}

fn failed(status: Option<u16>) {
   match status {
      Some(403) => screen::toast("Spotify Premium is needed to control playback"),
      Some(404) => screen::toast("Open Spotify on one of your devices first"),
      Some(429) => screen::toast("Spotify is busy. Try again in a moment"),
      _ => screen::toast("Spotify did not respond. Try again"),
   }
}

struct SpotifyControls;

#[velacord_sdk::plugin(
   platform: "desktop",
   tags: Hook,
   description: "Shows what you are playing on Spotify above your account panel, with buttons to control it",
   warning: "Uses the Spotify account connected to Discord and asks Spotify every few seconds what you are playing. Button presses are sent to Spotify",
   version: "1.0.4",
   author: "Velacord",
)]
impl Plugin for SpotifyControls {
   async fn start() -> Result<(), String> {
      let panel = screen::add_panel(None).map_err(|err| err.name().to_owned())?;
      STATE.with_borrow_mut(|state| state.panel = Some(panel));
      app::later(Hook::Poll, 0);
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Poll {
         app::log(Level::Debug, "spotify-controls: watching the player");
         poll().await;
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      if matches!(event, Touch::Pressed) && tag != Hook::Poll {
         press(tag).await;
      }
   }
}
