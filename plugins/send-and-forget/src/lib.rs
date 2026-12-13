use std::cell::RefCell;

use velacord::plugin::{
   log::{
      Level,
      write,
   },
   tweaks::{
      Held,
      take,
   },
};
use velacord_sdk::Tweak;

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct SendAndForget;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   description: "Stays in the current channel after forwarding a message to one channel or DM (Desktop)",
   version: "0.2.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SendAndForget {
   async fn init() -> Result<(), String> {
      match take(Tweak::StayAfterForward.name()) {
         Ok(held) => HELD.set(Some(held)),
         Err(err) => {
            write(
               Level::Warn,
               &format!(
                  "the forward dialog is unavailable on this build of Phoenix: {}",
                  err.name()
               ),
            )
         },
      }
      Ok(())
   }
}
