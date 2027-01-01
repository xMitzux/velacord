mod friends;

use velacord_sdk::{
   Trouble,
   app,
   events,
   events::Heard,
   names,
   past,
   screen,
   sound,
   sound::Clip,
   tone::{
      Note,
      melody,
   },
   voice,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
   Relations,
}

velacord_sdk::options! {
   sound = switch(on),
      "Play a soft tone",
      "Play a short tone when someone who isn't your friend joins your voice channel";

   notify = switch(on),
      "Show who it is",
      "Also show a notification with their name";

   dms = switch(on),
      "Also in group calls",
      "Warn in group DM calls too, not only in server voice channels";

   volume = number(50.0),
      "Tone volume",
      "From 5 to 100";
}

fn tone() -> Vec<u8> {
   melody(
      &[
         Note::new(523.25, 140),
         Note::rest(60),
         Note::new(392.0, 220),
      ],
      0.45,
   )
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped first"
)]
fn volume(options: &Options) -> u8 {
   if options.volume.is_finite() {
      options.volume.clamp(5.0, 100.0) as u8
   } else {
      50
   }
}

async fn is_bot(user: u64) -> bool {
   let row = past::first(
      "SELECT json_extract(CAST(v AS TEXT), '$.bot') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   row.text(0)
      .is_some_and(|flag| flag == "1" || flag == "true")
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
      match sound::play(Clip::Bytes(tone()), volume(&options)).await {
         Ok(()) | Err(Trouble::Busy) => {},
         Err(err) => app::note(&format!("voice-stranger-alert: play: {}", err.name())),
      }
   }
   if options.notify {
      let name = names::person(user).await;
      let place = if guild.is_some() {
         names::place(channel, guild).await
      } else {
         "your call".to_owned()
      };
      screen::notify(&screen::Note::new(
         "Someone new is listening",
         &format!("{name} joined {place}. They aren't your friend"),
      ));
   }
}

struct VoiceStrangerAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Plays a soft tone when someone who isn't your friend joins the voice channel you are talking in, so nobody listens in unnoticed",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceStrangerAlert {
   async fn start() -> Result<(), String> {
      events::watch(voice::EVENTS.map(|event| (Hook::Voice, event)));
      events::watch(friends::EVENTS.map(|event| (Hook::Relations, event)));
      friends::load().await;
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      if tag == Hook::Relations {
         friends::handle(&payload.name, &json);
         return;
      }
      let Some(me) = app::me() else {
         return;
      };
      for change in voice::handle(&payload.name, &json) {
         if change.seeding
            || change.user == me
            || !friends::loaded()
            || friends::is_friend(change.user)
         {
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

   async fn account(_user: u64) {
      friends::load().await;
   }
}
