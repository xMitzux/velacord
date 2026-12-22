use std::cell::RefCell;

use velacord::plugin::{
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   ui::toast,
};
use velacord_sdk::{
   Event,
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

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Target {
   #[choice(value = "dnd", label = "Do Not Disturb")]
   Dnd,
   #[choice(value = "idle", label = "Idle")]
   Idle,
   #[choice(value = "online", label = "Online")]
   Online,
   #[choice(value = "invisible", label = "Invisible")]
   Invisible,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "statusToSet",
      title = "Status while playing",
      description = "The status you get while Discord shows you playing a game",
      default = Target::Dnd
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
   hooks:    Vec<Subscription>,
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
   let account = current_user();
   for _ in 0..TRIES {
      let Some(body) = current_settings().await.and_then(|settings| change(&settings, status, None, now())) else {
         write(Level::Warn, "auto-dnd-while-playing: the current settings could not be read, status left alone");
         return false;
      };
      if !still() || current_user() != account {
         return false;
      }
      STATE.with_borrow_mut(|state| state.expected = Some(status.to_owned()));
      let result = send(Write {
         method: WriteMethod::Patch,
         path:   SETTINGS_PATH.to_owned(),
         body:   Some(body),
      })
      .await;
      match result {
         Ok(response) if (200..300).contains(&response.status) => {
            STATE.with_borrow_mut(|state| state.status = Some(status.to_owned()));
            return true;
         },
         Ok(response) if response.status == 429 => {
            STATE.with_borrow_mut(|state| state.expected = None);
            sleep(retry_after(&response.body)).await;
         },
         Ok(response) => {
            write(Level::Warn, &format!("auto-dnd-while-playing: HTTP {}", response.status));
            return false;
         },
         Err(err) => {
            write(Level::Warn, &format!("auto-dnd-while-playing: {err:?}"));
            return false;
         },
      }
   }
   write(Level::Warn, "auto-dnd-while-playing: Discord kept asking to wait");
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

fn playing_in(sessions: &Value) -> bool {
   sessions.items().iter().any(|session| {
      session
         .get("activities")
         .is_some_and(|activities| {
            activities
               .items()
               .iter()
               .any(|activity| activity.get("type").and_then(|kind| kind.unsigned()) == Some(PLAYING))
         })
   })
}

async fn current_settings() -> Option<String> {
   let response = match get(SETTINGS_PATH.to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => response,
      Ok(response) => {
         write(Level::Warn, &format!("auto-dnd-while-playing: reading the status returned {}", response.status));
         return None;
      },
      Err(err) => {
         write(Level::Warn, &format!("auto-dnd-while-playing: reading the status failed: {err:?}"));
         return None;
      },
   };
   Value::parse(&response.body)?.get("settings")?.text()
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
   let target = Options::load().status_to_set.as_str();
   if playing {
      let Some(current) = real_status().await else {
         return;
      };
      if current == target || current == "invisible" {
         return;
      }
      STATE.with_borrow_mut(|state| state.saved = Some(current));
      if set_status(target, is_playing).await {
         toast(&format!("Playing a game: status set to {}", label(target)));
      } else if is_playing() {
         STATE.with_borrow_mut(|state| state.saved = None);
         toast("Could not change your status for the game");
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
      toast(&format!("Game closed: status set back to {}", label(&saved)));
   } else if waits_for_restore() {
      STATE.with_borrow_mut(|state| state.saved = None);
      toast("Could not set your status back after the game");
   }
}

struct AutoDndWhilePlaying;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [gateway, discord_write],
   description: "Switches your status to Do Not Disturb (or another status you pick) while you play a game and switches it back afterwards",
   warning: "Changes the status of your account by itself when a game starts and ends. If Discord closes during a game, the status stays changed",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AutoDndWhilePlaying {
   async fn init() -> Result<(), String> {
      let all = || {
         Filter {
            channel: None,
            guild:   None,
            author:  None,
         }
      };
      let hooks = vec![
         subscribe(Hook::Ready.into(), Event::Ready.name(), all()).map_err(|err| err.name().to_owned())?,
         subscribe(Hook::Sessions.into(), SESSIONS_REPLACE, all())
            .map_err(|_| "This Discord version does not report the games you play".to_owned())?,
         subscribe(Hook::Settings.into(), Event::UserSettingsProtoUpdate.name(), all())
            .map_err(|err| err.name().to_owned())?,
      ];
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Ready => {
            let account = json.get("user").and_then(|user| user.get("id")).and_then(|id| id.unsigned());
            if account != current_user() {
               return;
            }
            let status = json
               .get("user_settings_proto")
               .and_then(|proto| proto.text())
               .and_then(|proto| status_in(&proto))
               .map(|found| found.unwrap_or_else(|| "online".to_owned()));
            STATE.with_borrow_mut(|state| {
               state.status = status;
               state.saved = None;
               state.expected = None;
            });
            if let Some(sessions) = json.get("sessions") {
               follow_games(playing_in(&sessions)).await;
            }
         },
         Hook::Sessions => follow_games(playing_in(&json)).await,
         Hook::Settings => {
            let Some(settings) = json.get("settings") else {
               return;
            };
            if settings.get("type").and_then(|kind| kind.unsigned()) != Some(1) {
               return;
            }
            let partial = json.get("partial").and_then(|flag| flag.boolean()).unwrap_or(false);
            let Some(found) = settings
               .get("proto")
               .and_then(|proto| proto.text())
               .and_then(|proto| status_in(&proto))
            else {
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
