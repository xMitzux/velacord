use std::sync::Arc;

use wasmtime::component::{
   Accessor,
   HasSelf,
};

use crate::{
   Platform,
   ShareRefusal,
   permissions::Permission,
   wasm::{
      Guest,
      Shared,
      bindings::velacord::api::share::{
         Host,
         HostWithStore,
         Source,
      },
      calls::owner,
      media::allowed,
      session::aside,
      trouble::{
         Trouble,
         platform,
      },
   },
};

async fn share(
   plugin: &Arc<Shared>,
   work: impl FnOnce(&dyn Platform) -> Result<(), ShareRefusal> + Send + 'static,
) -> Result<(), Trouble> {
   if !allowed(plugin, Permission::Sharing) {
      return Err(Trouble::NotAllowed);
   }
   let platform = platform()?;
   let done = aside(plugin, move || work(platform)).await;
   Ok(done.ok_or(Trouble::Failed)??)
}

impl Host for Guest {
   fn sources(&mut self) -> Vec<Source> {
      if !allowed(&self.plugin, Permission::Sharing) {
         return Vec::new();
      }
      let screens = crate::platform().map(|platform| platform.screens());
      let screens = screens.into_iter().flatten();
      screens.map(|(key, name)| Source { key, name }).collect()
   }

   fn front_window(&mut self) -> Option<String> {
      if !allowed(&self.plugin, Permission::Sharing) {
         return None;
      }
      crate::platform()?.front_window()
   }
}

impl<T: Send> HostWithStore<T> for HasSelf<Guest> {
   async fn begin(accessor: &Accessor<T, Self>, source: String) -> Result<(), Trouble> {
      share(&owner(accessor), move |platform| {
         platform.start_sharing(&source)
      })
      .await
   }

   async fn end(accessor: &Accessor<T, Self>, key: String) -> Result<(), Trouble> {
      share(&owner(accessor), move |platform| {
         platform.stop_sharing(&key)
      })
      .await
   }
}
