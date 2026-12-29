use std::cell::RefCell;

use velacord_sdk::tweaks::{
   self,
   Kept,
   Tweak,
};

thread_local! {
   static OPEN_LIST: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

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
      let open_list = tweaks::take(Tweak::ExpandProfileRoles).map_err(|err| {
         format!(
            "The role list can't be kept open in this Discord version: {}",
            err.name()
         )
      })?;
      OPEN_LIST.set(Some(open_list));
      Ok(())
   }
}
