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

struct AlwaysExpandRoles;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   description: "Always expands the role list in profile popouts (Desktop)",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AlwaysExpandRoles {
   async fn init() -> Result<(), String> {
      match take(Tweak::ExpandProfileRoles.name()) {
         Ok(held) => HELD.set(Some(held)),
         Err(err) => {
            write(
               Level::Warn,
               &format!(
                  "profile popouts cannot expand their roles on this build of Phoenix: {}",
                  err.name()
               ),
            )
         },
      }
      Ok(())
   }
}
