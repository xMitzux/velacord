use std::cell::RefCell;

use velacord::plugin::tweaks::{
   Held,
   take,
};
use velacord_sdk::Tweak;

thread_local! {
   static ENTER_KEY: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct CtrlEnterSend;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   description: "Makes Enter start a new line, so a message only goes out when you press Ctrl+Enter (Desktop)",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CtrlEnterSend {
   async fn init() -> Result<(), String> {
      let held = take(Tweak::CtrlEnterSend.name())
         .map_err(|err| format!("The Enter key can't be changed in this Discord: {}", err.name()))?;
      ENTER_KEY.set(Some(held));
      Ok(())
   }
}
