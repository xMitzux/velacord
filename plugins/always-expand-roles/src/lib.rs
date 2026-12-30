use velacord_sdk::{
   Hold,
   tweaks,
   tweaks::Tweak,
};

struct AlwaysExpandRoles;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Opens the full role list in the small profile right away, without an extra click (Desktop)",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AlwaysExpandRoles {
   async fn start() -> Result<(), String> {
      tweaks::take(Tweak::ExpandProfileRoles)
         .needed("The role list can't be kept open in this Discord version")?;
      Ok(())
   }
}
