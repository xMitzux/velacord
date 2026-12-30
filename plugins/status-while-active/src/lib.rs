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
   store,
};

const SAVED_KEY: &str = "statusBeforeVoice";

velacord_sdk::options! {
   status_in_voice = one_of Target {
      *Dnd "Do Not Disturb",
      Idle "Idle",
      Online "Online",
      Invisible "Invisible",
   },
      "Status while in voice",
      "The status you get while you are in a voice channel or call. If you are \
                     Invisible, you stay Invisible";
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Voice,
   Settings,
}

#[derive(Default)]
struct State {
   status:   Option<String>,
   voice:    Option<Option<u64>>,
   expected: Option<String>,
   target:   Option<Target>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn is_on_a_call() -> bool {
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
         if state.status.is_some() {
            remember_saved(None);
         }
         state.expected = None;
      }
      state.status = Some(status);
   });
}

async fn current_status() -> Option<String> {
   let status = status::current().await?;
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
   if use_status(wanted, is_on_a_call).await {
      screen::toast(&format!(
         "In voice: status set to {}",
         status::label(wanted)
      ));
   } else if is_on_a_call() {
      remember_saved(None);
      screen::toast("Couldn't change your status for voice");
   }
}

async fn left() {
   let Some(saved) = saved_status() else {
      return;
   };
   let still = || !is_on_a_call() && saved_status().is_some();
   let Some(current) = current_status().await else {
      remember_saved(None);
      screen::toast("Couldn't set your status back after voice");
      return;
   };
   if current == saved || current != target().name() {
      remember_saved(None);
      return;
   }
   if use_status(&saved, still).await {
      remember_saved(None);
      screen::toast(&format!(
         "Left voice: status set back to {}",
         status::label(&saved)
      ));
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
      .and_then(|state| state.channel())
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
      events::listen(Hook::Voice, Event::VoiceStateUpdate, all())
         .needed("This Discord version doesn't tell plugins when you join voice")?;

      events::watch([
         (Hook::Ready, Event::Ready),
         (Hook::Settings, Event::UserSettingsProtoUpdate),
      ]);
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
            let channel = json.channel();
            follow_voice(channel).await;
         },
         Hook::Settings => {
            if let Some(status) = status::after_change(&json) {
               heard_status(status);
            }
         },
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      let picked = options.status_in_voice;
      STATE.with_borrow_mut(|state| state.target = Some(picked));
      screen::toast(&format!(
         "Saved. In voice you will show as {}",
         status::label(picked.name())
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
