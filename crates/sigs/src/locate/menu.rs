mod icons;
mod message;
mod push;
mod submenu;
mod targets;

pub(super) use self::targets::{
   item_new,
   item_select,
};
pub use self::{
   icons::names_of_icons,
   message::{
      MenuOnMessage,
      MenuShape,
      menu_for_message,
   },
   submenu::{
      SubmenuShape,
      submenu,
   },
   targets::{
      AddRow,
      ItemMenu,
      TargetMenu,
      TargetMenus,
      menus_on_target,
   },
};
