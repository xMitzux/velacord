use phoenix_hook::image::Image;
use phoenix_runtime::WhereInMenu;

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
   plugin_row_came,
   plugin_row_left,
   plugin_tab_came,
   plugin_tab_left,
};
pub use icons::{
   discords_name_for,
   match_icon,
};
pub use message::message_of_menu;

use crate::located::LazyMap;

pub fn supports(menu: WhereInMenu) -> bool {
   match menu {
      WhereInMenu::Message => opened::is_hooked(),
      WhereInMenu::User | WhereInMenu::Channel | WhereInMenu::Guild | WhereInMenu::Camera => {
         targets::is_hooked(menu)
      },
      WhereInMenu::Role
      | WhereInMenu::StreamQuality
      | WhereInMenu::WatchedStream
      | WhereInMenu::Folder => places::is_hooked(menu),
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   icons::install(image);
   let is_known = crate::X86_STUB || cfg!(arm64_desktop);
   if !is_known || !opened::install(image, ix) {
      return;
   }
   targets::install(image, ix);
   if crate::X86_STUB {
      places::install_roles(image, ix);
      places::install_streams(image, ix);
      places::install_folders(image, ix);
   }
}
