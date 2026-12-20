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
use velacord_sdk::Tweak;

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct GetPastVoiceBlocks;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   description: "For calls that never connect because your internet provider blocks Discord voice. When a call starts, it first sends two tiny extra packets to Discord's voice server, which gets past some of these blocks. Turn it on only if calls don't connect. Windows only.",
   warning: "Sends two tiny empty packets to the Discord voice server of each call you join, right before Discord's own. Nothing is saved and nothing goes anywhere else",
   version: "0.1.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GetPastVoiceBlocks {
   async fn init() -> Result<(), String> {
      match take(Tweak::VoiceUnblock.name()) {
         Ok(held) => HELD.set(Some(held)),
         Err(err) => {
            write(
               Level::Warn,
               &format!("voice blocks stay as they are here: {}", err.name()),
            )
         },
      }
      Ok(())
   }
}
