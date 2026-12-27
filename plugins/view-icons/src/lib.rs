use std::cell::RefCell;

use velacord::plugin::tweaks::{
   Held,
   take,
};
use velacord_sdk::Tweak;

thread_local! {
   static AVATAR_BUTTONS: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct ViewIcons;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   description: "Lets you copy or save a profile picture when you have it open in full size (Desktop)",
   version: "1.1.1",
   author: "Velacord",
   unlisted: true,
)]
impl Plugin for ViewIcons {
   async fn init() -> Result<(), String> {
      let avatar_buttons = take(Tweak::SaveAvatars.name()).map_err(|err| {
         format!(
            "Copying and saving profile pictures isn't possible in this Discord version: {}",
            err.name()
         )
      })?;
      AVATAR_BUTTONS.set(Some(avatar_buttons));
      Ok(())
   }
}
