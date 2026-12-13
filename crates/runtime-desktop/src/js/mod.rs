pub mod commands;
pub mod fonts;
pub mod native;
pub mod themes;
pub mod ui;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use phoenix_runtime::ShortcutSpec as Shortcut;
use rquickjs::{
   Ctx,
   Function,
   JsLifetime,
};

use crate::{
   accessories,
   context_menu,
   double_click,
   emoji,
   holds,
   js::{
      commands::Registered,
      ui::{
         DesktopAccessory,
         DesktopAction,
         DesktopMember,
      },
   },
   looks::{
      self,
      Owner,
   },
   members::Place,
   server_tooltip,
   shortcuts,
   sticker,
   toolbar,
};

#[derive(Default)]
pub struct Desktop<'js> {
   pub accessories:      RefCell<Vec<DesktopAccessory<'js>>>,
   pub members:          RefCell<Vec<DesktopMember<'js>>>,
   pub headers:          RefCell<Vec<DesktopMember<'js>>>,
   pub server_tooltips:  RefCell<Vec<DesktopMember<'js>>>,
   pub channels:         RefCell<Vec<DesktopMember<'js>>>,
   pub actions:          RefCell<Vec<DesktopAction<'js>>>,
   pub page_buttons:     RefCell<HashMap<u64, (u64, String, Function<'js>)>>,
   pub notices:          RefCell<HashMap<u64, (String, Function<'js>)>>,
   pub emoji_pickers:    RefCell<Vec<(u64, String)>>,
   pub sticker_pickers:  RefCell<Vec<(u64, String, Function<'js>)>>,
   pub double_taps:      RefCell<Vec<(u64, String, Function<'js>)>>,
   pub header_buttons:   RefCell<Vec<(u64, String, Function<'js>)>>,
   pub composer_buttons: RefCell<Vec<(u64, String, Function<'js>)>>,
   pub rail_buttons:     RefCell<Vec<(u64, String, Function<'js>)>>,
   pub shortcuts:        RefCell<Vec<(u64, String, Shortcut, Function<'js>)>>,
   pub user_panels:      RefCell<Vec<(u64, String)>>,
   pub user_panel_buttons: RefCell<Vec<ui::UserPanelPress<'js>>>,
   pub commands:         RefCell<HashMap<String, Registered<'js>>>,
}

impl<'js> Desktop<'js> {
   pub const fn decorations(&self, place: Place) -> &RefCell<Vec<DesktopMember<'js>>> {
      match place {
         Place::Members => &self.members,
         Place::Headers => &self.headers,
         Place::Channels => &self.channels,
      }
   }
}

unsafe impl<'js> JsLifetime<'js> for Desktop<'js> {
   type Changed<'to> = Desktop<'to>;
}

fn unload_server_tooltips(registry: &Desktop<'_>, name: &str) {
   let mut tooltips = registry.server_tooltips.borrow_mut();
   let before = tooltips.len();
   tooltips.retain(|entry| entry.plugin != name);
   if tooltips.len() != before {
      server_tooltip::set_active_count(tooltips.len());
      server_tooltip::clear_cache();
   }
}

pub fn unload(ctx: &Ctx<'_>, name: &str) {
   let Some(registry) = ctx.userdata::<Desktop<'_>>() else {
      return;
   };
   let mut list = registry.accessories.borrow_mut();
   let before = list.len();
   list.retain(|entry| entry.plugin != name);
   if list.len() != before {
      accessories::set_active_count(list.len());
      accessories::clear_cache();
      accessories::redraw();
   }
   drop(list);

   unload_server_tooltips(&registry, name);

   for place in [Place::Members, Place::Headers, Place::Channels] {
      let mut decorations = registry.decorations(place).borrow_mut();
      let before = decorations.len();
      decorations.retain(|entry| entry.plugin != name);
      if decorations.len() != before {
         place.decorations().set_active_count(decorations.len());
         place.decorations().clear_cache();
         place.redraw();
      }
   }

   let mut actions = registry.actions.borrow_mut();
   let before_actions = actions.len();
   actions.retain(|entry| entry.plugin != name);
   if actions.len() != before_actions {
      let meta = actions.iter().map(DesktopAction::meta).collect();
      context_menu::sync_actions(meta);
   }
   drop(actions);

   registry
      .page_buttons
      .borrow_mut()
      .retain(|_, (_, plugin, _)| plugin != name);
   registry
      .notices
      .borrow_mut()
      .retain(|_, (plugin, _)| plugin != name);
   crate::notices::remove_plugin(name);

   let mut pickers = registry.emoji_pickers.borrow_mut();
   pickers.retain(|(_, plugin)| plugin != name);
   emoji::unlock(!pickers.is_empty());
   drop(pickers);

   registry.sticker_pickers.borrow_mut().retain(|(_, plugin, _)| plugin != name);
   sticker::set_active(!registry.sticker_pickers.borrow().is_empty());

   let mut taps = registry.double_taps.borrow_mut();
   taps.retain(|(_, plugin, _)| plugin != name);
   double_click::set_active(!taps.is_empty());
   drop(taps);

   registry
      .header_buttons
      .borrow_mut()
      .retain(|(id, plugin, _)| {
         let held = plugin == name;
         if held {
            toolbar::remove(*id);
         }
         !held
      });

   ui::unload_composer_buttons(&registry, name);
   ui::unload_rail_buttons(&registry, name);

   registry
      .shortcuts
      .borrow_mut()
      .retain(|(_, plugin, shortcut, _)| {
         let held = plugin == name;
         if held {
            shortcuts::release(shortcut);
         }
         !held
      });

   ui::unload_user_panels(&registry, name);
   crate::views::remove(None, name);

   holds::forget(name);
   commands::unload(&registry, name);
   looks::release(&Owner::Js(name.to_owned()));
}
