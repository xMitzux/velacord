use std::cell::RefCell;

use velacord::plugin::tweaks::{
   Held,
   take,
};
use velacord_sdk::Tweak;

thread_local! {
   static OPEN_LIST: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct AlwaysExpandRoles;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   description: "Opens the full role list in the small profile right away, without an extra click (Desktop)",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AlwaysExpandRoles {
   async fn init() -> Result<(), String> {
      let open_list = take(Tweak::ExpandProfileRoles.name()).map_err(|err| {
         format!(
            "The role list can't be kept open in this Discord version: {}",
            err.name()
         )
      })?;
      OPEN_LIST.set(Some(open_list));
      Ok(())
   }
}
