use phoenix_hook::image::Image;
use phoenix_runtime::MenuTarget;

mod answers;
mod entries;
mod icons;
mod message;
mod native;
mod opened;
mod places;
mod plain;
mod targets;

pub use answers::message_changed;
#[cfg(x86_desktop)]
pub use answers::{
   new_menu,
   thaw,
};
pub use entries::{
   tab_added,
   tab_removed,
   wasm_added,
   wasm_removed,
};
pub use icons::{
   mana_name,
   map_icon,
};
pub use message::menu_message;

use crate::located::LazyIndex;

pub fn supports(menu: MenuTarget) -> bool {
   match menu {
      MenuTarget::Message => opened::is_hooked(),
      MenuTarget::User | MenuTarget::Channel | MenuTarget::Guild | MenuTarget::Camera => {
         targets::is_hooked(menu)
      },
      MenuTarget::Role
      | MenuTarget::StreamQuality
      | MenuTarget::WatchedStream
      | MenuTarget::Folder => places::is_hooked(menu),
   }
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   icons::install(image);
   let is_known = crate::X86_CODE || cfg!(arm64_desktop);
   if is_known && opened::install(image, ix) && crate::X86_CODE {
      targets::install(image, ix);
      places::install_roles(image, ix);
      places::install_streams(image, ix);
      places::install_folders(image, ix);
   }
}
