use velacord_sdk::{
   app,
   chat,
};

impl Multiplier {
   const fn factor(self) -> f32 {
      match self {
         Self::One => 1.0,
         Self::OneHalf => 1.5,
         Self::Two => 2.0,
         Self::TwoHalf => 2.5,
         Self::Three => 3.0,
         Self::ThreeHalf => 3.5,
         Self::Four => 4.0,
         Self::FourHalf => 4.5,
         Self::Five => 5.0,
      }
   }
}

velacord_sdk::options! {
   multiplier = one_of Multiplier {
      One as "1" "1x (200%)",
      *OneHalf as "1.5" "1.5x (300%)",
      Two as "2" "2x (400%)",
      TwoHalf as "2.5" "2.5x (500%)",
      Three as "3" "3x (600%)",
      ThreeHalf as "3.5" "3.5x (700%)",
      Four as "4" "4x (800%)",
      FourHalf as "4.5" "4.5x (900%)",
      Five as "5" "5x (1000%)",
   },
      "Volume multiplier",
      "How far the user and stream volume sliders go. 1x keeps Discord's 200%";
}

fn apply(options: &Options) {
   if !chat::louder(options.multiplier.factor()) {
      app::note("volume-booster: the volume sliders cannot be changed on this build of Discord");
   }
}

struct VolumeBooster;

#[velacord_sdk::plugin(
   options: Options,
   description: "Lets you turn the user and stream volume up past 200% and remembers it for every person",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VolumeBooster {
   async fn start() -> Result<(), String> {
      apply(&Options::load());
      Ok(())
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
