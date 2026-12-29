use std::cell::RefCell;

use velacord_sdk::tweaks::{
   self,
   Kept,
   Tweak,
};

thread_local! {
   static FRAME: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

struct NativeTitlebar;

#[velacord_sdk::plugin(
   platform: "linux",
   description: "Gives Discord the normal window frame of your desktop, with your system's own buttons (Linux, applies after a restart)",
   version: "0.1.1",
   author: "Velacord",
)]
impl Plugin for NativeTitlebar {
   async fn start() -> Result<(), String> {
      let held = tweaks::take(Tweak::NativeTitlebar).map_err(|err| {
         format!(
            "The window frame of your system can't be used: {}",
            err.name()
         )
      })?;
      FRAME.set(Some(held));
      Ok(())
   }
}
