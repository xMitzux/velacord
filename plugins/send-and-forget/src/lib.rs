use std::cell::RefCell;

use velacord_sdk::tweaks::{
   self,
   Kept,
   Tweak,
};

thread_local! {
   static STAY: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

struct SendAndForget;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Keeps you in the channel you are reading when you forward a message to one channel or person (Desktop)",
   version: "0.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SendAndForget {
   async fn start() -> Result<(), String> {
      let held = tweaks::take(Tweak::StayAfterForward).map_err(|err| {
         format!(
            "Discord can't be kept in the channel after a forward: {}",
            err.name()
         )
      })?;
      STAY.set(Some(held));
      Ok(())
   }
}
