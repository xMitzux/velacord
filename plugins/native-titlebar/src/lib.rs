use std::cell::RefCell;

use velacord::plugin::tweaks::{
   Held,
   take,
};
use velacord_sdk::Tweak;

thread_local! {
   static FRAME: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct NativeTitlebar;

#[velacord_sdk::plugin(
   platform: "linux",
   grants: [],
   description: "Gives Discord the normal window frame of your desktop, with your system's own buttons (Linux, applies after a restart)",
   version: "0.1.1",
   author: "Velacord",
)]
impl Plugin for NativeTitlebar {
   async fn init() -> Result<(), String> {
      let held = take(Tweak::NativeTitlebar.name())
         .map_err(|err| format!("The window frame of your system can't be used: {}", err.name()))?;
      FRAME.set(Some(held));
      Ok(())
   }
}
