use velacord_sdk::{
   Hold,
   tweaks,
   tweaks::Tweak,
};

struct ScrollSpeedFix;

#[velacord_sdk::plugin(
   platform: "linux",
   description: "One step of the mouse wheel goes further in chats if Discord is zoomed in (Linux)",
   version: "0.1.1",
   author: "Velacord",
)]
impl Plugin for ScrollSpeedFix {
   async fn start() -> Result<(), String> {
      tweaks::take(Tweak::WheelLineHeight)
         .needed("The mouse wheel can't be changed in this Discord")?;
      Ok(())
   }
}
