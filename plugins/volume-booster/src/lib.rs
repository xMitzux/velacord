use velacord_sdk::{
   app,
   chat,
};

#[derive(Clone, Copy, PartialEq, velacord_sdk::Offers)]
enum Multiplier {
   #[offer(value = "1", label = "1x (200%)")]
   One,
   #[offer(value = "1.5", label = "1.5x (300%)")]
   OneHalf,
   #[offer(value = "2", label = "2x (400%)")]
   Two,
   #[offer(value = "2.5", label = "2.5x (500%)")]
   TwoHalf,
   #[offer(value = "3", label = "3x (600%)")]
   Three,
   #[offer(value = "3.5", label = "3.5x (700%)")]
   ThreeHalf,
   #[offer(value = "4", label = "4x (800%)")]
   Four,
   #[offer(value = "4.5", label = "4.5x (900%)")]
   FourHalf,
   #[offer(value = "5", label = "5x (1000%)")]
   Five,
}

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

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "multiplier",
      title = "Volume multiplier",
      about = "How far the user and stream volume sliders go. 1x keeps Discord's 200%",
      usual = Multiplier::OneHalf
   )]
   multiplier: Multiplier,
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
