use std::cell::RefCell;

use velacord_sdk::tweaks::{
   self,
   Kept,
   Tweak,
};

thread_local! {
   static STILL: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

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
      let still = tweaks::take(Tweak::NoHaptics).map_err(|err| {
         format!(
            "Discord's vibration can't be switched off here: {}",
            err.name()
         )
      })?;
      STILL.set(Some(still));
      Ok(())
   }
}
