use velacord_sdk::{
   app,
   tweaks::{
      self,
      Dial,
      Kept,
   },
};

velacord_sdk::memory! {
   LEVEL: Option<Kept>;
}

velacord_sdk::options! {
   volume = number(50.0),
      "Volume",
      "Loudness of Discord's own sounds in percent. 0 is silent, 100 is Discord's normal volume";
}

impl Options {
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "the number is between 0 and 100"
   )]
   fn percent(&self) -> u8 {
      self.volume.round().clamp(0.0, 100.0) as u8
   }
}

fn play_at(percent: u8) -> Result<(), String> {
   let level = tweaks::turn(Dial::SoundVolume(percent))
      .map_err(|err| format!("Discord's sounds can't be changed here: {}", err.name()))?;
   LEVEL.set(Some(level));
   Ok(())
}

struct NotificationVolume;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Turns down Discord's own sounds, like new messages and ringing, without touching voices in a call",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NotificationVolume {
   async fn start() -> Result<(), String> {
      play_at(Options::load().percent())
   }

   async fn changed(_key: OptionsKey, options: Options) {
      if let Err(why) = play_at(options.percent()) {
         app::warn(&why);
      }
   }
}
