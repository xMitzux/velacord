use velacord_sdk::{
   Hold,
   tweaks,
   tweaks::Tweak,
};

struct FavoriteAnything;

#[velacord_sdk::plugin(
   platform: ["android", "ios", "windows-x86_64", "linux-x86_64"],
   description: "Puts the star for GIF favorites on pictures and links to pictures too. Works on Windows, x86-64 Linux and in the picture viewer on Android and iOS. Only phones also get it on videos",
   version: "0.4.4",
   author: "Velacord",
)]
impl Plugin for FavoriteAnything {
   async fn start() -> Result<(), String> {
      tweaks::take(Tweak::FavoriteMedia)
         .needed("The favorite star can't be added to pictures in this Discord version")?;
      Ok(())
   }
}
