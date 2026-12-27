use std::cell::RefCell;

use velacord::plugin::tweaks::{
   Held,
   take,
};
use velacord_sdk::Tweak;

thread_local! {
   static WHEEL: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct ScrollSpeedFix;

#[velacord_sdk::plugin(
   platform: "linux",
   grants: [],
   description: "Makes the mouse wheel scroll further in messages and DMs when Discord is zoomed in (Linux desktop)",
   version: "0.1.1",
   author: "Velacord",
)]
impl Plugin for ScrollSpeedFix {
   async fn init() -> Result<(), String> {
      let held = take(Tweak::WheelLineHeight.name())
         .map_err(|err| format!("The mouse wheel can't be changed in this Discord: {}", err.name()))?;
      WHEEL.set(Some(held));
      Ok(())
   }
}
