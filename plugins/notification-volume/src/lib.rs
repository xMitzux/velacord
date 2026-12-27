use std::cell::RefCell;

use velacord::plugin::{
   log::{
      Level,
      write,
   },
   tweaks::{
      Held,
      take,
   },
};
use velacord_sdk::sound_volume;

thread_local! {
   static LEVEL: RefCell<Option<Held>> = const { RefCell::new(None) };
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "volume",
      title = "Volume",
      description = "Loudness of Discord's own sounds in percent. 0 is silent, 100 is Discord's normal volume",
      default = 50.0
   )]
   volume: f64,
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
   let level = take(&sound_volume(percent))
      .map_err(|err| format!("Discord's sounds can't be changed here: {}", err.name()))?;
   LEVEL.set(Some(level));
   Ok(())
}

struct NotificationVolume;

#[velacord_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [],
   description: "Turns down Discord's own sounds, like new messages and ringing, without touching voices in a call",
   version: "0.1.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NotificationVolume {
   async fn init() -> Result<(), String> {
      play_at(Options::load().percent())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      if let Err(why) = play_at(options.percent()) {
         write(Level::Warn, &why);
      }
   }
}
