use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   Tree,
   Trouble,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   screen,
   sound::{
      self,
      Clip,
   },
   tone::{
      Note,
      melody,
   },
};

const MINUTE_MS: f64 = 60_000.0;
const LONGEST_WAIT_MINUTES: f64 = 240.0;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
   Remind,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "minutes",
      title = "Remind me every",
      about = "Minutes between reminders, at least 1",
      usual = 5.0
   )]
   minutes:  f64,
   #[option(
      key = "deafened",
      title = "Also while deafened",
      about = "Remind you too while your sound is off, not just your microphone",
      usual = false
   )]
   deafened: bool,
   #[option(
      key = "volume",
      title = "Volume",
      about = "From 0 to 100",
      usual = 50.0
   )]
   volume:   f64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Seat {
   channel:  Option<u64>,
   muted:    bool,
   deafened: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reminder {
   Muted,
   Deafened,
}

impl Seat {
   const fn reminder(self, deafened_too: bool) -> Option<Reminder> {
      if self.channel.is_none() {
         return None;
      }
      if self.deafened {
         return if deafened_too {
            Some(Reminder::Deafened)
         } else {
            None
         };
      }
      if self.muted {
         Some(Reminder::Muted)
      } else {
         None
      }
   }
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
   static SEAT: Flag<Seat> = Flag::new(Seat::default());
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
   reason = "clamped to 1..=240 minutes first"
)]
fn wait_ms(options: &Options) -> u32 {
   let minutes = if options.minutes.is_finite() {
      options.minutes
   } else {
      5.0
   };
   (minutes.clamp(1.0, LONGEST_WAIT_MINUTES) * MINUTE_MS).round() as u32
}

fn double_tone() -> Vec<u8> {
   melody(
      &[
         Note::new(587.33, 140),
         Note::rest(90),
         Note::new(587.33, 140),
      ],
      0.5,
   )
}

fn flag(json: &Tree, key: &str) -> bool {
   json.field(key).and_then(|value| value.as_truth()) == Some(true)
}

fn seat_of(json: &Tree) -> Seat {
   Seat {
      channel:  json.id("channel_id"),
      muted:    flag(json, "self_mute"),
      deafened: flag(json, "self_deaf"),
   }
}

fn restart() {
   let round = ROUND.get() + 1;
   ROUND.set(round);
   if SEAT.get().reminder(options().deafened).is_some() {
      app::later(Hook::Remind, round);
   }
}

fn voice_changed(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   if json.id("user_id") != Some(me) {
      return;
   }
   let fresh = seat_of(json);
   let before = SEAT.replace(fresh);
   let deafened_too = options().deafened;
   if before.channel != fresh.channel
      || before.reminder(deafened_too) != fresh.reminder(deafened_too)
   {
      restart();
   }
}

async fn chime(options: &Options) {
   match sound::play(Clip::Bytes(double_tone()), volume(options)).await {
      Ok(()) | Err(Trouble::Busy) => {},
      Err(err) => {
         app::warn(&format!("mute-reminder: play: {}", err.name()));
         if !WARNED.replace(true) {
            screen::toast("Mute Reminder can't play sounds on this computer");
         }
      },
   }
}

async fn remind(round: u64) {
   loop {
      app::sleep(wait_ms(&options())).await;
      if ROUND.get() != round {
         return;
      }
      let options = options();
      match SEAT.get().reminder(options.deafened) {
         Some(Reminder::Muted) => screen::toast("You are still muted"),
         Some(Reminder::Deafened) => screen::toast("You are still deafened"),
         None => return,
      }
      chime(&options).await;
   }
}

struct MuteReminder;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Reminds you with a soft tone every few minutes while you sit muted in a voice channel",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for MuteReminder {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hook = events::listen(Hook::Voice, Event::VoiceStateUpdate, all)
         .map_err(|err| format!("voice events are not available: {}", err.name()))?;
      HOOKS.set(vec![hook]);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag == Hook::Remind {
         remind(id).await;
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Voice {
         voice_changed(payload);
      }
   }

   async fn changed(key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
      if matches!(key, OptionsKey::Minutes | OptionsKey::Deafened) {
         restart();
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reminds_only_in_voice_and_muted() {
      let muted = Seat {
         channel:  Some(1),
         muted:    true,
         deafened: false,
      };
      let deaf = Seat {
         deafened: true,
         ..muted
      };
      assert_eq!(muted.reminder(false), Some(Reminder::Muted));
      assert_eq!(deaf.reminder(false), None);
      assert_eq!(deaf.reminder(true), Some(Reminder::Deafened));
      assert_eq!(
         Seat {
            channel: None,
            ..muted
         }
         .reminder(true),
         None
      );
      assert_eq!(
         Seat {
            muted: false,
            ..muted
         }
         .reminder(true),
         None
      );
   }
}
