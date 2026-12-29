use std::cell::RefCell;

use velacord_sdk::tweaks::{
   self,
   Kept,
   Tweak,
};

thread_local! {
   static WHEEL: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

struct ScrollSpeedFix;

#[velacord_sdk::plugin(
   platform: "linux",
   description: "Makes the mouse wheel scroll further in messages and DMs when Discord is zoomed in (Linux desktop)",
   version: "0.1.1",
   author: "Velacord",
)]
impl Plugin for ScrollSpeedFix {
   async fn start() -> Result<(), String> {
      let held = tweaks::take(Tweak::WheelLineHeight).map_err(|err| {
         format!(
            "The mouse wheel can't be changed in this Discord: {}",
            err.name()
         )
      })?;
      WHEEL.set(Some(held));
      Ok(())
   }
}
