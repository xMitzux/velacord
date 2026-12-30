use velacord_sdk::{
   Hold,
   tweaks,
   tweaks::Tweak,
};

struct NoF1;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Makes the F1 key do nothing in Discord, so the help page doesn't open by accident (Desktop)",
   version: "0.1.1",
   author: "Velacord",
)]
impl Plugin for NoF1 {
   async fn start() -> Result<(), String> {
      tweaks::take(Tweak::NoF1).needed("F1 can't be switched off in this Discord")?;
      Ok(())
   }
}
