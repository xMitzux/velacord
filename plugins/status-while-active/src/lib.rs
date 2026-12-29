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
   store,
};

const SETTINGS_PATH: &str = "/users/@me/settings-proto/1";
const SAVED_KEY: &str = "statusBeforeVoice";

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
      key = "statusInVoice",
      title = "Status while in voice",
      about = "The status you get while you are in a voice channel or call. If you are \
                     Invisible, you stay Invisible",
      usual = Target::Dnd
   )]
   status_in_voice: Target,
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Voice,
   Settings,
}

#[derive(Default)]
struct State {
   hooks:    Vec<Listener>,
   status:   Option<String>,
   voice:    Option<Option<u64>>,
   expected: Option<String>,
   target:   Option<Target>,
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

fn in_voice() -> bool {
   STATE.with_borrow(|state| matches!(state.voice, Some(Some(_))))
}

fn target() -> Target {
   STATE.with_borrow_mut(|state| {
      *state
         .target
         .get_or_insert_with(|| Options::load().status_in_voice)
   })
}

fn saved_status() -> Option<String> {
   store::load::<Tree>(SAVED_KEY)
      .and_then(|value| value.as_text())
      .filter(|status| !status.is_empty())
}

fn remember_saved(status: Option<&str>) {
   match status {
      Some(status) => {
         if let Err(err) = store::write(SAVED_KEY, &format!("\"{status}\"")) {
            app::warn(&format!(
               "status-while-active: could not keep the old status: {err:?}"
            ));
         }
      },
      None => store::forget(SAVED_KEY),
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
            "status-while-active: the current settings could not be read, status left alone",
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
            app::warn(&format!("status-while-active: HTTP {}", response.status));
            return false;
         },
         Err(err) => {
            app::warn(&format!("status-while-active: {err:?}"));
            return false;
         },
      }
   }
   app::warn("status-while-active: Discord kept asking to wait");
   false
}

fn heard_status(status: String) {
   STATE.with_borrow_mut(|state| {
      if state.expected.as_deref() == Some(status.as_str()) {
         state.expected = None;
      } else if state.status.as_deref() != Some(status.as_str()) {
         if state.status.is_some() {
            remember_saved(None);
         }
         state.expected = None;
      }
      state.status = Some(status);
   });
}

async fn current_settings() -> Option<String> {
   match rest::get(SETTINGS_PATH.to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => {
         response.body.tree()?.at("settings")?.as_text()
      },
      _ => None,
   }
}

async fn current_status() -> Option<String> {
   let status = status_in(&current_settings().await?)?.unwrap_or_else(|| "online".to_owned());
   STATE.with_borrow_mut(|state| state.status = Some(status.clone()));
   Some(status)
}

async fn joined() {
   let wanted = target().name();
   let Some(current) = current_status().await else {
      return;
   };
   if current == wanted || current == "invisible" {
      return;
   }
   remember_saved(Some(&current));
   if set_status(wanted, in_voice).await {
      screen::toast(&format!("In voice: status set to {}", label(wanted)));
   } else if in_voice() {
      remember_saved(None);
      screen::toast("Couldn't change your status for voice");
   }
}

async fn left() {
   let Some(saved) = saved_status() else {
      return;
   };
   let still = || !in_voice() && saved_status().is_some();
   let Some(current) = current_status().await else {
      remember_saved(None);
      screen::toast("Couldn't set your status back after voice");
      return;
   };
   if current == saved || current != target().name() {
      remember_saved(None);
      return;
   }
   if set_status(&saved, still).await {
      remember_saved(None);
      screen::toast(&format!("Left voice: status set back to {}", label(&saved)));
   } else if still() {
      remember_saved(None);
      screen::toast("Couldn't set your status back after voice");
   }
}

fn own_voice_in_ready(json: &Tree, me: u64) -> Option<u64> {
   json
      .list("guilds")
      .iter()
      .flat_map(|guild| guild.list("voice_states"))
      .find(|state| state.id("user_id") == Some(me))
      .and_then(|state| state.id("channel_id"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
   Joined,
   Left,
   Stayed,
}

const fn step(before: Option<Option<u64>>, channel: Option<u64>) -> Step {
   match (before, channel) {
      (None | Some(None), Some(_)) => Step::Joined,
      (None | Some(Some(_)), None) => Step::Left,
      (Some(Some(_)), Some(_)) | (Some(None), None) => Step::Stayed,
   }
}

async fn follow_voice(channel: Option<u64>) {
   let before = STATE.with_borrow_mut(|state| state.voice.replace(channel));
   match step(before, channel) {
      Step::Joined => joined().await,
      Step::Left => left().await,
      Step::Stayed => {},
   }
}

struct StatusWhileActive;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Switches your status to Do Not Disturb (or another status you pick) while you are in voice and switches it back when you leave",
   warning: "Changes your Discord status by itself when you join or leave voice",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StatusWhileActive {
   async fn start() -> Result<(), String> {
      let all = || Only::ALL;
      let voice = events::listen(Hook::Voice, Event::VoiceStateUpdate, all())
         .map_err(|_| "This Discord version doesn't tell plugins when you join voice".to_owned())?;
      let mut hooks = vec![voice];
      for (hook, event) in [
         (Hook::Ready, Event::Ready),
         (Hook::Settings, Event::UserSettingsProtoUpdate),
      ] {
         match events::listen(hook, event, all()) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{} is not followed: {err:?}", event.name())),
         }
      }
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
            let voice = app::me().and_then(|me| own_voice_in_ready(&json, me));
            STATE.with_borrow_mut(|state| {
               state.status = status;
               state.expected = None;
               state.voice = Some(voice);
            });
         },
         Hook::Voice => {
            let Some(me) = app::me() else {
               return;
            };
            if json.id("user_id") != Some(me) {
               return;
            }
            let channel = json.id("channel_id");
            follow_voice(channel).await;
         },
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

   async fn changed(_key: OptionsKey, options: Options) {
      let picked = options.status_in_voice;
      STATE.with_borrow_mut(|state| state.target = Some(picked));
      screen::toast(&format!(
         "Saved. In voice you will show as {}",
         label(picked.name())
      ));
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Step,
      step,
   };

   #[test]
   fn the_first_call_after_turning_on_counts() {
      assert_eq!(step(None, Some(1)), Step::Joined);
      assert_eq!(step(None, None), Step::Left);
   }

   #[test]
   fn only_joining_and_leaving_count() {
      assert_eq!(step(Some(None), Some(1)), Step::Joined);
      assert_eq!(step(Some(Some(1)), None), Step::Left);
      assert_eq!(step(Some(Some(1)), Some(2)), Step::Stayed);
      assert_eq!(step(Some(None), None), Step::Stayed);
   }
}
