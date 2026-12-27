use std::cell::RefCell;

use velacord::plugin::tweaks::{
   Held,
   take,
};
use velacord_sdk::Tweak;

thread_local! {
   static STILL: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct NoHaptics;

#[velacord_sdk::plugin(
   platform: "mobile",
   grants: [],
   description: "Stops the phone from vibrating when you press or hold something in Discord",
   version: "0.2.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoHaptics {
   async fn init() -> Result<(), String> {
      let still = take(Tweak::NoHaptics.name())
         .map_err(|err| format!("Discord's vibration can't be switched off here: {}", err.name()))?;
      STILL.set(Some(still));
      Ok(())
   }
}
