use velacord_sdk::{
   Hold,
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   screen,
   status,
   status::{
      Custom,
      Moment,
      Outcome,
   },
};

const SESSIONS_REPLACE: &str = "SESSIONS_REPLACE";
const PLAYING: u64 = 0;

velacord_sdk::options! {
   status_to_set = one_of Target {
      *Dnd "Do Not Disturb",
      Idle "Idle",
      Online "Online",
      Invisible "Invisible",
   },
      "Status while playing",
      "The status you get while Discord shows you playing a game";
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Sessions,
   Settings,
}

#[derive(Default)]
struct State {
   status:   Option<String>,
   playing:  bool,
   saved:    Option<String>,
   expected: Option<String>,
}

velacord_sdk::memory! {
   STATE: State;
}

async fn use_status(status: &str, still: impl Fn() -> bool) -> bool {
   let outcome = status::set(
      status,
      |_| Custom::Keep,
      |moment| {
         let sends = moment == Moment::Sending;
         if sends && !still() {
            return false;
         }
         let expected = sends.then(|| status.to_owned());
         STATE.with_borrow_mut(|state| state.expected = expected);
         true
      },
   )
   .await;
   let is_set = outcome == Outcome::Set;
   if is_set {
      STATE.with_borrow_mut(|state| state.status = Some(status.to_owned()));
   }
   is_set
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
      let Some(current) = status::current().await else {
         return;
      };
      if current == target || current == "invisible" {
         return;
      }
      STATE.with_borrow_mut(|state| state.saved = Some(current));
      if use_status(target, is_playing).await {
         screen::toast(&format!(
            "Playing a game: status set to {}",
            status::label(target)
         ));
      } else if is_playing() {
         STATE.with_borrow_mut(|state| state.saved = None);
         screen::toast("Could not change your status for the game");
      }
      return;
   }
   let Some(saved) = STATE.with_borrow(|state| state.saved.clone()) else {
      return;
   };
   if status::current()
      .await
      .is_some_and(|current| current == saved || current != target)
   {
      STATE.with_borrow_mut(|state| state.saved = None);
      return;
   }
   if use_status(&saved, waits_for_restore).await {
      STATE.with_borrow_mut(|state| state.saved = None);
      screen::toast(&format!(
         "Game closed: status set back to {}",
         status::label(&saved)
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
      events::listen(Hook::Ready, Event::Ready, all()).hold()?;
      events::listen(Hook::Sessions, SESSIONS_REPLACE, all())
         .needed("This Discord version does not report the games you play")?;
      events::listen(Hook::Settings, Event::UserSettingsProtoUpdate, all()).hold()?;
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
            let status = status::at_start(&json);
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
            if let Some(status) = status::after_change(&json) {
               heard_status(status);
            }
         },
      }
   }
}
