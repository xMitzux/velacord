use velacord_sdk::{
   Hold,
   tweaks,
   tweaks::Tweak,
};

struct NoHaptics;

#[velacord_sdk::plugin(
   platform: "mobile",
   description: "Stops the phone from vibrating when you press or hold something in Discord",
   version: "0.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoHaptics {
   async fn start() -> Result<(), String> {
      tweaks::take(Tweak::NoHaptics).needed("Discord's vibration can't be switched off here")?;
      Ok(())
   }
}
