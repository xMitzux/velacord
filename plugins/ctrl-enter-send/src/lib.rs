use velacord_sdk::{
   Hold,
   tweaks,
   tweaks::Tweak,
};

struct CtrlEnterSend;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Makes Enter start a new line, so a message only goes out when you press Ctrl+Enter (Desktop)",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CtrlEnterSend {
   async fn start() -> Result<(), String> {
      tweaks::take(Tweak::CtrlEnterSend)
         .needed("The Enter key can't be changed in this Discord")?;
      Ok(())
   }
}
