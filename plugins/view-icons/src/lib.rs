use std::cell::RefCell;

use velacord_sdk::tweaks::{
   self,
   Kept,
   Tweak,
};

thread_local! {
   static AVATAR_BUTTONS: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

struct ViewIcons;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Lets you copy or save a profile picture when you have it open in full size (Desktop)",
   version: "1.1.1",
   author: "Velacord",
   unlisted: true,
)]
impl Plugin for ViewIcons {
   async fn start() -> Result<(), String> {
      let avatar_buttons = tweaks::take(Tweak::SaveAvatars).map_err(|err| {
         format!(
            "Copying and saving profile pictures isn't possible in this Discord version: {}",
            err.name()
         )
      })?;
      AVATAR_BUTTONS.set(Some(avatar_buttons));
      Ok(())
   }
}
