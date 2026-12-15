use velacord::plugin::{
   log::{
      Level,
      write,
   },
   ui::set_volume_boost,
};

#[derive(Clone, Copy, PartialEq, velacord_sdk::Choice)]
enum Multiplier {
   #[choice(value = "1", label = "1x (200%)")]
   One,
   #[choice(value = "1.5", label = "1.5x (300%)")]
   OneHalf,
   #[choice(value = "2", label = "2x (400%)")]
   Two,
   #[choice(value = "2.5", label = "2.5x (500%)")]
   TwoHalf,
   #[choice(value = "3", label = "3x (600%)")]
   Three,
   #[choice(value = "3.5", label = "3.5x (700%)")]
   ThreeHalf,
   #[choice(value = "4", label = "4x (800%)")]
   Four,
   #[choice(value = "4.5", label = "4.5x (900%)")]
   FourHalf,
   #[choice(value = "5", label = "5x (1000%)")]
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

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "multiplier",
      title = "Volume multiplier",
      description = "How far the user and stream volume sliders go. 1x keeps Discord's 200%",
      default = Multiplier::OneHalf
   )]
   multiplier: Multiplier,
}

fn apply(options: &Options) {
   if !set_volume_boost(options.multiplier.factor()) {
      write(Level::Info, "volume-booster: the volume sliders cannot be changed on this build of Discord");
   }
}

struct VolumeBooster;

#[velacord_sdk::plugin(
   settings: Options,
   description: "Lets you turn the user and stream volume up past 200% and remembers it for every person",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VolumeBooster {
   async fn init() -> Result<(), String> {
      apply(&Options::load());
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
