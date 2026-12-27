use std::cell::RefCell;

use velacord::plugin::tweaks::{
   Held,
   take,
};
use velacord_sdk::Tweak;

thread_local! {
   static F1_KEY: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct NoF1;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   description: "Makes the F1 key do nothing in Discord, so the help page doesn't open by accident (Desktop)",
   version: "0.1.0",
   author: "Velacord",
)]
impl Plugin for NoF1 {
   async fn init() -> Result<(), String> {
      let held = take(Tweak::NoF1.name())
         .map_err(|err| format!("F1 can't be switched off in this Discord: {}", err.name()))?;
      F1_KEY.set(Some(held));
      Ok(())
   }
}
