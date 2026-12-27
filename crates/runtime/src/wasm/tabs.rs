use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::{
      exports::velacord::plugin::ui_handler::Event as UiEvent,
      velacord::plugin::{
         types::Icon,
         ui::{
            HostProfileTab,
            UiError,
         },
      },
   },
   calls::{
      Registry,
      tell_ui,
   },
   next_id,
   ui::{
      Mounted,
      Node,
      picture,
      platform,
      refusal,
   },
};
use crate::WasmTab;

static TABS: Registry<()> = Registry::new();

pub struct ProfileTab(WasmTab);

impl Drop for ProfileTab {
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
   ) -> Result<Resource<ProfileTab>, UiError> {
      let platform = platform()?;
      let tab = WasmTab {
         id: next_id(),
         plugin: self.plugin.name.clone(),
         title,
         icon: None,
         priority,
      };
      TABS.add(tab.id, self.target(tag), ());
      if let Err(refused) = platform.tab_added(&tab) {
         TABS.remove(tab.id);
         return Err(refusal(refused));
      }
      self
         .table
         .push(ProfileTab(tab))
         .map_err(|_| UiError::Failed)
   }
}

impl HostProfileTab for Guest {
   fn show(
      &mut self,
      tab: Resource<ProfileTab>,
      user: u64,
      root: Resource<Node>,
   ) -> Result<Resource<Mounted>, UiError> {
      let tab = self.table.get(&tab).map_err(|_| UiError::Failed)?.0.clone();
      self.show_page(tab.title.clone(), &root, Some((&tab, user)))
   }

   fn set_icon(&mut self, tab: Resource<ProfileTab>, icon: Icon) -> Result<(), UiError> {
      let platform = platform()?;
      self.may_show(picture(&icon))?;
      let ProfileTab(tab) = self.table.get_mut(&tab).map_err(|_| UiError::Failed)?;
      tab.icon = Some(icon.into());
      platform.tab_removed(tab);
      platform.tab_added(tab).map_err(refusal)
   }

   fn drop(&mut self, tab: Resource<ProfileTab>) -> wasmtime::Result<()> {
      self.table.delete(tab)?;
      Ok(())
   }
}

pub fn opened(tab: u64, user: u64) {
   if let Some((session, tag)) = TABS.reach(tab) {
      tell_ui(&session, tag, UiEvent::Opened(user));
   }
}
