use velacord_sdk::{
   Hold,
   tweaks,
   tweaks::Tweak,
};

struct GetPastVoiceBlocks;

#[velacord_sdk::plugin(
   platform: "windows",
   description: "For calls that never connect because your internet provider blocks Discord voice. When a call starts, it first sends two tiny extra packets to Discord's voice server, which gets past some of these blocks. Turn it on only if calls don't connect. Windows only.",
   warning: "Sends two tiny empty packets to the Discord voice server of each call you join, right before Discord's own. Nothing is saved and nothing goes anywhere else",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GetPastVoiceBlocks {
   async fn start() -> Result<(), String> {
      tweaks::take(Tweak::VoiceUnblock).offer("voice blocks stay as they are here");
      Ok(())
   }
}
