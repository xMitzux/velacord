use velacord_sdk::{
   Hold,
   tweaks,
   tweaks::Tweak,
};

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
      tweaks::take(Tweak::SaveAvatars)
         .needed("Copying and saving profile pictures isn't possible in this Discord version")?;
      Ok(())
   }
}
