use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   rest::{
      self,
      Method,
   },
   screen,
   status::{
      TRIES,
      change,
      retry_after,
      status_in,
   },
};

const SESSIONS_REPLACE: &str = "SESSIONS_REPLACE";
const SETTINGS_PATH: &str = "/users/@me/settings-proto/1";
const PLAYING: u64 = 0;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Target {
   #[offer(value = "dnd", label = "Do Not Disturb")]
   Dnd,
   #[offer(value = "idle", label = "Idle")]
   Idle,
   #[offer(value = "online", label = "Online")]
   Online,
   #[offer(value = "invisible", label = "Invisible")]
   Invisible,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "statusToSet",
      title = "Status while playing",
      about = "The status you get while Discord shows you playing a game",
      usual = Target::Dnd
   )]
   status_to_set: Target,
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Sessions,
   Settings,
}

#[derive(Default)]
struct State {
   hooks:    Vec<Listener>,
   status:   Option<String>,
   playing:  bool,
   saved:    Option<String>,
   expected: Option<String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

fn label(status: &str) -> &str {
   match status {
      "dnd" => "Do Not Disturb",
      "idle" => "Idle",
      "invisible" => "Invisible",
      "online" => "Online",
      other => other,
   }
}

async fn set_status(status: &str, still: impl Fn() -> bool) -> bool {
   let account = app::me();
   for _ in 0..TRIES {
      let Some(body) = current_settings()
         .await
         .and_then(|settings| change(&settings, status, None, app::clock()))
      else {
         app::warn(
            "auto-dnd-while-playing: the current settings could not be read, status left alone",
         );
         return false;
      };
      if !still() || app::me() != account {
         return false;
      }
      STATE.with_borrow_mut(|state| state.expected = Some(status.to_owned()));
      let result = rest::send(Method::Patch, SETTINGS_PATH.to_owned(), Some(body)).await;
      match result {
         Ok(response) if (200..300).contains(&response.status) => {
            STATE.with_borrow_mut(|state| state.status = Some(status.to_owned()));
            return true;
         },
         Ok(response) if response.status == 429 => {
            STATE.with_borrow_mut(|state| state.expected = None);
            app::sleep(retry_after(&response.body.text())).await;
         },
         Ok(response) => {
            app::warn(&format!("auto-dnd-while-playing: HTTP {}", response.status));
            return false;
         },
         Err(err) => {
            app::warn(&format!("auto-dnd-while-playing: {err:?}"));
            return false;
         },
      }
   }
   app::warn("auto-dnd-while-playing: Discord kept asking to wait");
   false
}

fn heard_status(status: String) {
   STATE.with_borrow_mut(|state| {
      if state.expected.as_deref() == Some(status.as_str()) {
         state.expected = None;
      } else if state.status.as_deref() != Some(status.as_str()) {
         state.saved = None;
         state.expected = None;
      }
      state.status = Some(status);
   });
}

fn is_playing() -> bool {
   STATE.with_borrow(|state| state.playing)
}

fn waits_for_restore() -> bool {
   STATE.with_borrow(|state| !state.playing && state.saved.is_some())
}

fn playing_in(sessions: &Tree) -> bool {
   sessions.items().iter().any(|session| {
      session.at("activities").is_some_and(|activities| {
         activities
            .items()
            .iter()
            .any(|activity| activity.id("type") == Some(PLAYING))
      })
   })
}

async fn current_settings() -> Option<String> {
   let response = match rest::get(SETTINGS_PATH.to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => response,
      Ok(response) => {
         app::warn(&format!(
            "auto-dnd-while-playing: reading the status returned {}",
            response.status
         ));
         return None;
      },
      Err(err) => {
         app::warn(&format!(
            "auto-dnd-while-playing: reading the status failed: {err:?}"
         ));
         return None;
      },
   };
   response.body.tree()?.text("settings")
}

async fn real_status() -> Option<String> {
   Some(status_in(&current_settings().await?)?.unwrap_or_else(|| "online".to_owned()))
}

async fn follow_games(playing: bool) {
   let changed = STATE.with_borrow_mut(|state| {
      let changed = state.playing != playing;
      state.playing = playing;
      changed
   });
   if !changed {
      return;
   }
   let target = Options::load().status_to_set.name();
   if playing {
      let Some(current) = real_status().await else {
         return;
      };
      if current == target || current == "invisible" {
         return;
      }
      STATE.with_borrow_mut(|state| state.saved = Some(current));
      if set_status(target, is_playing).await {
         screen::toast(&format!("Playing a game: status set to {}", label(target)));
      } else if is_playing() {
         STATE.with_borrow_mut(|state| state.saved = None);
         screen::toast("Could not change your status for the game");
      }
      return;
   }
   let Some(saved) = STATE.with_borrow(|state| state.saved.clone()) else {
      return;
   };
   if real_status()
      .await
      .is_some_and(|current| current == saved || current != target)
   {
      STATE.with_borrow_mut(|state| state.saved = None);
      return;
   }
   if set_status(&saved, waits_for_restore).await {
      STATE.with_borrow_mut(|state| state.saved = None);
      screen::toast(&format!(
         "Game closed: status set back to {}",
         label(&saved)
      ));
   } else if waits_for_restore() {
      STATE.with_borrow_mut(|state| state.saved = None);
      screen::toast("Could not set your status back after the game");
   }
}

struct AutoDndWhilePlaying;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Switches your status to Do Not Disturb (or another status you pick) while you play a game and switches it back afterwards",
   warning: "Changes the status of your account by itself when a game starts and ends. If Discord closes during a game, the status stays changed",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AutoDndWhilePlaying {
   async fn start() -> Result<(), String> {
      let all = || Only::ALL;
      let hooks = vec![
         events::listen(Hook::Ready, Event::Ready, all()).map_err(|err| err.name().to_owned())?,
         events::listen(Hook::Sessions, SESSIONS_REPLACE, all())
            .map_err(|_| "This Discord version does not report the games you play".to_owned())?,
         events::listen(Hook::Settings, Event::UserSettingsProtoUpdate, all())
            .map_err(|err| err.name().to_owned())?,
      ];
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Ready => {
            let account = json.id("user/id");
            if account != app::me() {
               return;
            }
            let status = json
               .text("user_settings_proto")
               .and_then(|proto| status_in(&proto))
               .map(|found| found.unwrap_or_else(|| "online".to_owned()));
            STATE.with_borrow_mut(|state| {
               state.status = status;
               state.saved = None;
               state.expected = None;
            });
            if let Some(sessions) = json.at("sessions") {
               follow_games(playing_in(&sessions)).await;
            }
         },
         Hook::Sessions => follow_games(playing_in(&json)).await,
         Hook::Settings => {
            let Some(settings) = json.at("settings") else {
               return;
            };
            if settings.id("type") != Some(1) {
               return;
            }
            let partial = json.truth("partial").unwrap_or(false);
            let Some(found) = settings.text("proto").and_then(|proto| status_in(&proto)) else {
               return;
            };
            match found {
               Some(status) => heard_status(status),
               None if !partial => heard_status("online".to_owned()),
               None => {},
            }
         },
      }
   }
}
