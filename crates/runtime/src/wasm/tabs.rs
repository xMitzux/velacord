use std::sync::{
   Mutex,
   Weak,
   atomic::{
      AtomicU64,
      Ordering,
   },
};

use wasmtime::component::Resource;

use crate::{
   IconSpec,
   WasmTab,
   wasm::{
      Guest,
      bindings::{
         exports::velacord::plugin::ui_handler::Event as UiEvent,
         velacord::plugin::{
            types::Icon,
            ui,
         },
      },
      imports::{
         Mounted,
         Node,
         icon_uri,
         place_here,
         refusal,
      },
      lock,
      session::Session,
   },
};

struct Registration {
   tab:     WasmTab,
   session: Weak<Session>,
   tag:     u32,
}

static TABS: Mutex<Vec<Registration>> = Mutex::new(Vec::new());

pub struct ProfileTab(WasmTab);

impl Drop for ProfileTab {
   fn drop(&mut self) {
      lock(&TABS).retain(|registration| registration.tab.id != self.0.id);
      if let Some(platform) = crate::platform() {
         platform.tab_removed(&self.0);
      }
   }
}

impl Guest {
   pub(crate) fn add_tab(
      &mut self,
      tag: u32,
      title: String,
      priority: i32,
   ) -> Result<Resource<ProfileTab>, ui::UiError> {
      static NEXT: AtomicU64 = AtomicU64::new(1);

      let platform = crate::platform().ok_or(ui::UiError::NotOnThisPlatform)?;
      let tab = WasmTab {
         id: NEXT.fetch_add(1, Ordering::Relaxed),
         plugin: self.plugin.name.clone(),
         title,
         icon: None,
         priority,
      };
      lock(&TABS).push(Registration {
         tab: tab.clone(),
         session: self.session.clone(),
         tag,
      });
      if let Err(refused) = platform.tab_added(&tab) {
         lock(&TABS).retain(|registration| registration.tab.id != tab.id);
         return Err(refusal(refused));
      }
      self
         .table
         .push(ProfileTab(tab))
         .map_err(|_| ui::UiError::Failed)
   }
}

impl ui::HostProfileTab for Guest {
   fn show(
      &mut self,
      tab: Resource<ProfileTab>,
      user: u64,
      root: Resource<Node>,
   ) -> Result<Resource<Mounted>, ui::UiError> {
      let tab = self
         .table
         .get(&tab)
         .map_err(|_| ui::UiError::Failed)?
         .0
         .clone();
      self.show_page(tab.title.clone(), &root, Some((&tab, user)))
   }

   fn set_icon(&mut self, tab: Resource<ProfileTab>, icon: Icon) -> Result<(), ui::UiError> {
      let platform = crate::platform().ok_or(ui::UiError::NotOnThisPlatform)?;
      if icon_uri(&icon).is_some_and(|uri| !self.plugin.permissions.image(uri)) {
         return Err(ui::UiError::Refused);
      }
      let tab = &mut self
         .table
         .get_mut(&tab)
         .map_err(|_| ui::UiError::Failed)?
         .0;
      tab.icon = Some(IconSpec::from(icon));
      if let Some(registration) = lock(&TABS)
         .iter_mut()
         .find(|registration| registration.tab.id == tab.id)
      {
         registration.tab = tab.clone();
      }
      platform.tab_removed(tab);
      platform.tab_added(tab).map_err(refusal)
   }

   fn drop(&mut self, tab: Resource<ProfileTab>) -> wasmtime::Result<()> {
      self.table.delete(tab)?;
      Ok(())
   }
}

pub fn opened(tab: u64, user: u64) {
   let Some((session, tag)) = lock(&TABS)
      .iter()
      .find(|registration| registration.tab.id == tab)
      .and_then(|registration| Some((registration.session.upgrade()?, registration.tag)))
   else {
      return;
   };
   let place = place_here();
   session.run(Box::new(move |accessor, exports| {
      Box::pin(async move {
         match exports.ui.as_ref() {
            Some(handler) => {
               handler
                  .call_on_event(accessor, tag, UiEvent::Opened(user), place)
                  .await
            },
            None => Ok(()),
         }
      })
   }));
}
