use velacord_sdk::{
   Hold,
   tweaks,
   tweaks::Tweak,
};

struct NativeTitlebar;

#[velacord_sdk::plugin(
   platform: "linux",
   description: "Gives Discord the normal window frame of your desktop, with your system's own buttons (Linux, applies after a restart)",
   version: "0.1.1",
   author: "Velacord",
)]
impl Plugin for NativeTitlebar {
   async fn start() -> Result<(), String> {
      tweaks::take(Tweak::NativeTitlebar)
         .needed("The window frame of your system can't be used")?;
      Ok(())
   }
}
