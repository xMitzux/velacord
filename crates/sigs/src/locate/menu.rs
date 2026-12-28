#[cfg(desktop_locators)] mod icons;
#[cfg(desktop_locators)] mod message;
#[cfg(desktop_locators)] mod push;
mod submenu;
#[cfg(desktop_locators)] mod targets;

pub use self::submenu::{
   SubmenuLayout,
   submenu,
};
#[cfg(desktop_locators)]
pub(super) use self::targets::{
   item_new,
   item_select,
};
#[cfg(desktop_locators)]
pub use self::{
   icons::icon_names,
   message::{
      MenuLayout,
      MessageMenu,
      message_context_menu,
   },
   targets::{
      ItemMenu,
      TargetMenu,
      TargetMenus,
      target_menus,
   },
};
