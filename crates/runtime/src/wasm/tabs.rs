use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::api::{
      base::Icon,
      screen::HostTab,
      view::Touch,
   },
   calls::{
      Registry,
      touched,
   },
   next_id,
   trouble::{
      Trouble,
      platform,
   },
   ui::{
      Node,
      Shown,
      picture,
   },
};
use crate::PluginTab;

static TABS: Registry<()> = Registry::new();

pub struct Tab(PluginTab);

impl Drop for Tab {
   fn drop(&mut self) {
      if TABS.remove(self.0.id).is_some()
         && let Some(platform) = crate::platform()
      {
         platform.tab_removed(&self.0);
      }
   }
}

impl Guest {
   pub(super) fn new_tab(
      &mut self,
      tag: u32,
      title: String,
      priority: i32,
   ) -> Result<Resource<Tab>, Trouble> {
      let platform = platform()?;
      let tab = PluginTab {
         id: next_id(),
         plugin: self.plugin.name.clone(),
         title,
         icon: None,
         priority,
      };
      TABS.add(tab.id, self.target(tag), ());
      if let Err(refused) = platform.tab_added(&tab) {
         TABS.remove(tab.id);
         return Err(refused.into());
      }
      self.keep(Tab(tab))
   }
}

impl HostTab for Guest {
   fn show(
      &mut self,
      tab: Resource<Tab>,
      person: u64,
      root: Resource<Node>,
   ) -> Result<Resource<Shown>, Trouble> {
      let tab = self.table.get(&tab).map_err(|_| Trouble::Failed)?.0.clone();
      self.put_page(tab.title.clone(), &root, Some((&tab, person)))
   }

   fn icon(&mut self, tab: Resource<Tab>, icon: Icon) -> Result<(), Trouble> {
      let platform = platform()?;
      self.may_show(picture(&icon))?;
      let Tab(tab) = self.table.get_mut(&tab).map_err(|_| Trouble::Failed)?;
      tab.icon = Some(icon.into());
      platform.tab_removed(tab);
      platform.tab_added(tab)?;
      Ok(())
   }

   fn drop(&mut self, tab: Resource<Tab>) -> wasmtime::Result<()> {
      self.table.delete(tab)?;
      Ok(())
   }
}

pub fn opened(tab: u64, person: u64) {
   if let Some((session, tag)) = TABS.reach(tab) {
      touched(&session, tag, Touch::Opened(person));
   }
}
