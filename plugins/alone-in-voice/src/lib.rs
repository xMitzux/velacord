use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::HashMap,
};

use velacord::plugin::{
   audio::{
      AudioError,
      Sound,
      play,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   ui::toast,
};
use velacord_sdk::{
   Event,
   tone::{
      Note,
      melody,
   },
};

const SETTLE_MS: u32 = 1500;
const MINUTE_MS: f64 = 60_000.0;
const LONGEST_WAIT_MINUTES: f64 = 1440.0;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Live,
   Bulk,
   Passive,
   Remind,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "reminder",
      title = "Remind me every few minutes",
      description = "Minutes between reminders while you stay alone. 0 turns reminders off",
      default = 0.0
   )]
   reminder: f64,
   #[setting(
      key = "volume",
      title = "Volume",
      description = "From 0 to 100",
      default = 50.0
   )]
   volume:   f64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static WHERE: RefCell<HashMap<u64, u64>> = RefCell::default();
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static ROUND: Flag<u64> = const { Flag::new(0) };
   static WARNED: Flag<bool> = const { Flag::new(false) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0..=100 first"
)]
fn volume(options: &Options) -> u8 {
   if options.volume.is_finite() {
      options.volume.clamp(0.0, 100.0).round() as u8
   } else {
      50
   }
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to at most one day in ms first"
)]
fn reminder_ms(options: &Options) -> Option<u32> {
   let minutes = options.reminder;
   (minutes.is_finite() && minutes >= 1.0)
      .then(|| (minutes.min(LONGEST_WAIT_MINUTES) * MINUTE_MS).round() as u32)
}

fn soft_tone() -> Vec<u8> {
   melody(&[Note::new(659.25, 220), Note::new(493.88, 320)], 0.5)
}

fn next_round() -> u64 {
   let round = ROUND.get() + 1;
   ROUND.set(round);
   round
}

fn remember(user: u64, channel: Option<u64>) -> Option<u64> {
   WHERE.with_borrow_mut(|places| {
      match channel {
         Some(channel) => places.insert(user, channel),
         None => places.remove(&user),
      }
   })
}

fn learn(json: &Value) {
   match json.kind() {
      JsonKind::Array => {
         for item in json.items() {
            learn(&item);
         }
      },
      JsonKind::Object => {
         if let Some(user) = json.get("user_id").and_then(|id| id.unsigned()) {
            remember(user, json.get("channel_id").and_then(|id| id.unsigned()));
            return;
         }
         for key in ["voice_states", "updated_voice_states", "guilds"] {
            if let Some(list) = json.get(key) {
               learn(&list);
            }
         }
      },
      _ => {},
   }
}

fn my_channel(me: u64) -> Option<u64> {
   WHERE.with_borrow(|places| places.get(&me).copied())
}

fn others_in(channel: u64, me: u64) -> usize {
   WHERE.with_borrow(|places| {
      places
         .iter()
         .filter(|&(&user, &place)| user != me && place == channel)
         .count()
   })
}

fn alone_in(channel: u64, me: u64) -> bool {
   my_channel(me) == Some(channel) && others_in(channel, me) == 0
}

async fn chime(options: &Options) {
   match play(Sound::Bytes(soft_tone()), volume(options)).await {
      Ok(()) | Err(AudioError::Busy) => {},
      Err(err) => {
         write(Level::Warn, &format!("alone-in-voice: play: {}", err.name()));
         if !WARNED.replace(true) {
            toast("Alone in Voice can't play sounds on this computer");
         }
      },
   }
}

fn left_you_alone(me: u64, mine: Option<u64>, user: u64, before: Option<u64>, after: Option<u64>) -> Option<u64> {
   let mine = mine?;
   (user != me && before == Some(mine) && after != Some(mine)).then_some(mine)
}

async fn live(json: &Value) {
   let Some(me) = current_user() else {
      return;
   };
   let Some(user) = json.get("user_id").and_then(|id| id.unsigned()) else {
      learn(json);
      return;
   };
   let after = json.get("channel_id").and_then(|id| id.unsigned());
   let mine = my_channel(me);
   let before = remember(user, after);
   if before == after {
      return;
   }
   if user == me || (mine.is_some() && after == mine) {
      next_round();
      return;
   }
   let Some(channel) = left_you_alone(me, mine, user, before, after) else {
      return;
   };
   if others_in(channel, me) > 0 {
      return;
   }
   let round = next_round();
   sleep(SETTLE_MS).await;
   if ROUND.get() != round || !alone_in(channel, me) {
      return;
   }
   toast("Everyone left, you are alone in voice");
   chime(&options()).await;
   if reminder_ms(&options()).is_some() {
      defer(Hook::Remind.into(), round);
   }
}

async fn remind(round: u64) {
   loop {
      let Some(wait) = reminder_ms(&options()) else {
         return;
      };
      sleep(wait).await;
      let Some(me) = current_user() else {
         return;
      };
      let still_alone = my_channel(me).is_some_and(|channel| alone_in(channel, me));
      if ROUND.get() != round || !still_alone {
         return;
      }
      toast("You are still alone in voice");
      chime(&options()).await;
   }
}

struct AloneInVoice;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, audio],
   settings: Options,
   description: "Plays a soft tone when the last other person leaves the voice channel you are in",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for AloneInVoice {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![subscribe(Hook::Live.into(), Event::VoiceStateUpdate.name(), all)?];
      for (hook, event) in [
         (Hook::Bulk, Event::GuildCreate),
         (Hook::Bulk, Event::ReadySupplemental),
         (Hook::Bulk, Event::CallCreate),
         (Hook::Passive, Event::PassiveUpdateV2),
      ] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => {
               write(
                  Level::Info,
                  &format!("alone-in-voice: {} is not followed: {}", event.name(), err.name()),
               );
            },
         }
      }
      HOOKS.set(hooks);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag == Hook::Remind {
         remind(id).await;
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Live => live(&json).await,
         Hook::Bulk | Hook::Passive => learn(&json),
         Hook::Remind => {},
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_others_leaving_your_channel_count() {
      assert_eq!(left_you_alone(1, Some(10), 2, Some(10), None), Some(10));
      assert_eq!(left_you_alone(1, Some(10), 2, Some(10), Some(11)), Some(10));
      assert_eq!(left_you_alone(1, Some(10), 2, Some(11), None), None);
      assert_eq!(left_you_alone(1, Some(10), 1, Some(10), None), None);
      assert_eq!(left_you_alone(1, None, 2, Some(10), None), None);
   }
}
