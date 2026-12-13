pub mod bridge;
pub mod messages;
pub mod mount;
pub mod page;
pub mod themes;
pub mod ui;
pub mod view;
pub mod wire;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use rquickjs::{
   Ctx,
   Function,
   JsLifetime,
};

use crate::{
   js::{
      messages::Picker,
      ui::Callbacks,
      view::EventHook,
   },
   patches::{
      self,
      ContributionId,
   },
};

pub struct Registered<'js> {
   pub plugin:     String,
   pub execute:    Function<'js>,
   pub declared: phoenix_runtime::js::commands::Declared<'js>,
}

#[derive(Default)]
pub struct Mobile<'js> {
   pub ui:            RefCell<HashMap<ContributionId, Callbacks<'js>>>,
   pub commands:      RefCell<HashMap<String, Registered<'js>>>,
   pub pickers:       RefCell<Vec<(u64, String, Function<'js>)>>,
   pub sticker_picks: RefCell<Vec<(u64, String, Function<'js>)>>,
   pub event_hooks:   RefCell<Vec<EventHook<'js>>>,
   pub node_watchers: RefCell<HashMap<u64, (String, Function<'js>)>>,
   pub open_pages:    RefCell<HashMap<u32, (String, Vec<Function<'js>>)>>,
   pub banners:       RefCell<HashMap<u32, (String, Function<'js>)>>,
   pub mounts:        RefCell<HashMap<u32, (String, Vec<Function<'js>>)>>,
}

unsafe impl<'js> JsLifetime<'js> for Mobile<'js> {
   type Changed<'to> = Mobile<'to>;
}

pub fn unload(ctx: &Ctx<'_>, name: &str) {
   if let Some(core) = ctx.userdata::<phoenix_runtime::js::Registry<'_>>() {
      patches::set_interceptors(core.interceptors.borrow().len());
   }
   let Some(registry) = ctx.userdata::<Mobile<'_>>() else {
      return;
   };
   registry
      .ui
      .borrow_mut()
      .retain(|_, callbacks| callbacks.plugin != name);
   registry
      .commands
      .borrow_mut()
      .retain(|_, registered| registered.plugin != name);
   for picker in Picker::ALL {
      let mut handlers = picker.handlers(&registry).borrow_mut();
      handlers.retain(|(_, plugin, _)| plugin != name);
      picker.count(handlers.len());
   }
   registry
      .event_hooks
      .borrow_mut()
      .retain(|hook| hook.plugin != name);
   registry
      .node_watchers
      .borrow_mut()
      .retain(|_, (plugin, _)| plugin != name);
   for id in take_owned(&registry.open_pages, name) {
      patches::pages::close_page(id);
   }
   for id in take_owned(&registry.banners, name) {
      patches::banners::dismiss_banner(id);
   }
   for id in take_owned(&registry.mounts, name) {
      patches::mount::unmount(id);
   }
   crate::bridge::forget_haptics(name);
   patches::forget(name);
}

fn take_owned<T>(map: &RefCell<HashMap<u32, (String, T)>>, plugin: &str) -> Vec<u32> {
   let mut map = map.borrow_mut();
   let owned = map
      .iter()
      .filter(|(_, (owner, _))| owner == plugin)
      .map(|(id, _)| *id)
      .collect::<Vec<_>>();
   for id in &owned {
      map.remove(id);
   }
   owned
}
