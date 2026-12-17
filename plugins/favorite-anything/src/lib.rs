use std::cell::RefCell;

use velacord::plugin::tweaks::{
   Held,
   take,
};
use velacord_sdk::Tweak;

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct FavoriteAnything;

#[velacord_sdk::plugin(
   platform: ["android", "ios", "windows-x86_64", "linux-x86_64"],
   grants: [],
   description: "Adds the GIF favorite star to images and image links (Windows, x86-64 Linux, Android and iOS media viewer). Videos only get it on phones",
   version: "0.4.3",
   author: "Velacord",
)]
impl Plugin for FavoriteAnything {
   async fn init() -> Result<(), String> {
      let held = take(Tweak::FavoriteMedia.name())
         .map_err(|err| format!("Media favorite buttons are unavailable: {}", err.name()))?;
      HELD.set(Some(held));
      Ok(())
   }
}
