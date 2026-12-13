mod cache;
mod friends;
mod voice;

use std::cell::RefCell;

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
   host::current_user,
   log::{
      Level,
      write,
   },
   ui::notify,
};
use velacord_sdk::tone::{
   Note,
   melody,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
   Relations,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "sound",
      title = "Play a soft tone",
      description = "Play a short tone when someone who isn't your friend joins your voice channel",
      default = true
   )]
   sound:    bool,
   #[setting(
      key = "notify",
      title = "Show who it is",
      description = "Also show a notification with their name",
      default = true
   )]
   notify:   bool,
   #[setting(
      key = "dms",
      title = "Also in group calls",
      description = "Warn in group DM calls too, not only in server voice channels",
      default = true
   )]
   dms:      bool,
   #[setting(
      key = "volume",
      title = "Tone volume",
      description = "From 5 to 100",
      default = 50.0
   )]
   volume:   f64,
}

thread_local! {
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
}

fn tone() -> Vec<u8> {
   melody(&[Note::new(523.25, 140), Note::rest(60), Note::new(392.0, 220)], 0.45)
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped first")]
fn volume(options: &Options) -> u8 {
   if options.volume.is_finite() { options.volume.clamp(5.0, 100.0) as u8 } else { 50 }
}

async fn is_bot(user: u64) -> bool {
   let row = cache::first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.bot') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   cache::cell_text(row.first()).is_some_and(|flag| flag == "1" || flag == "true")
}

async fn warn(user: u64, channel: u64, guild: Option<u64>) {
   let options = Options::load();
   if guild.is_none() && !options.dms {
      return;
   }
   if is_bot(user).await {
      return;
   }
   if options.sound {
      match play(Sound::Bytes(tone()), volume(&options)).await {
         Ok(()) | Err(AudioError::Busy) => {},
         Err(err) => write(Level::Info, &format!("voice-stranger-alert: play: {}", err.name())),
      }
   }
   if options.notify {
      let name = cache::user_name(user).await;
      let place = if guild.is_some() { cache::place_label(channel, guild).await } else { "your call".to_owned() };
      notify("Someone new is listening", Some(&format!("{name} joined {place}. They aren't your friend")), false);
   }
}

struct VoiceStrangerAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, audio],
   settings: Options,
   description: "Plays a soft tone when someone who isn't your friend joins the voice channel you are talking in, so nobody listens in unnoticed",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceStrangerAlert {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match subscribe(Hook::Voice.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("voice-stranger-alert: no {event} events: {}", err.name())),
         }
      }
      for event in friends::EVENTS {
         match subscribe(Hook::Relations.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("voice-stranger-alert: no {event} events: {}", err.name())),
         }
      }
      HOOKS.set(hooks);
      friends::load().await;
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      if tag == Hook::Relations {
         friends::handle(&payload.event(), &json);
         return;
      }
      let Some(me) = current_user() else {
         return;
      };
      for change in voice::handle(&payload.event(), &json) {
         if change.seeding || change.user == me || !friends::loaded() || friends::is_friend(change.user) {
            continue;
         }
         let Some(joined) = change.joined() else {
            continue;
         };
         let Some(mine) = voice::of(me) else {
            continue;
         };
         if mine.channel == joined {
            let guild = change.after.and_then(|after| after.guild);
            warn(change.user, joined, guild).await;
         }
      }
   }
}
