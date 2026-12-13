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

struct ViewIcons;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   description: "Lets you copy and save avatars opened in the media viewer (Desktop)",
   version: "1.1.0",
   author: "Velacord",
   unlisted: true,
)]
impl Plugin for ViewIcons {
   async fn init() -> Result<(), String> {
      match take(Tweak::SaveAvatars.name()) {
         Ok(held) => HELD.set(Some(held)),
         Err(err) => {
            write(
               Level::Warn,
               &format!(
                  "the avatar viewer is unavailable on this build of Phoenix: {}",
                  err.name()
               ),
            )
         },
      }
      Ok(())
   }
}
