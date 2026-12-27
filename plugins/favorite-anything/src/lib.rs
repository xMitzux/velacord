use std::cell::RefCell;

use velacord::plugin::tweaks::{
   Held,
   take,
};
use velacord_sdk::Tweak;

thread_local! {
   static PICTURE_STAR: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct FavoriteAnything;

#[velacord_sdk::plugin(
   platform: ["android", "ios", "windows-x86_64", "linux-x86_64"],
   grants: [],
   description: "Puts the star for GIF favorites on pictures and links to pictures too. Works on Windows, x86-64 Linux and in the picture viewer on Android and iOS. Only phones also get it on videos",
   version: "0.4.3",
   author: "Velacord",
)]
impl Plugin for FavoriteAnything {
   async fn init() -> Result<(), String> {
      let picture_star = take(Tweak::FavoriteMedia.name()).map_err(|err| {
         format!(
            "The favorite star can't be added to pictures in this Discord version: {}",
            err.name()
         )
      })?;
      PICTURE_STAR.set(Some(picture_star));
      Ok(())
   }
}
