use std::cell::RefCell;

use velacord_sdk::tweaks::{
   self,
   Kept,
   Tweak,
};

thread_local! {
   static F1_KEY: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

struct NoF1;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Makes the F1 key do nothing in Discord, so the help page doesn't open by accident (Desktop)",
   version: "0.1.1",
   author: "Velacord",
)]
impl Plugin for NoF1 {
   async fn start() -> Result<(), String> {
      let held = tweaks::take(Tweak::NoF1)
         .map_err(|err| format!("F1 can't be switched off in this Discord: {}", err.name()))?;
      F1_KEY.set(Some(held));
      Ok(())
   }
}
