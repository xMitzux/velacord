use wasmtime::component::{
   Accessor,
   HasSelf,
};

use crate::{
   ShareRefusal,
   permissions::Permission,
   wasm::{
      Guest,
      bindings::velacord::plugin::sharing::{
         self,
         Screen,
         SharingError,
      },
      imports::owner,
      media::allowed,
      session::off_thread,
   },
};

impl From<ShareRefusal> for SharingError {
   fn from(refusal: ShareRefusal) -> Self {
      match refusal {
         ShareRefusal::NotOnThisPlatform => Self::NotOnThisPlatform,
         ShareRefusal::NotReady => Self::NotReady,
         ShareRefusal::Gone => Self::Gone,
         ShareRefusal::Failed => Self::Failed,
      }
   }
}

impl sharing::Host for Guest {
   fn screens(&mut self) -> Vec<Screen> {
      if !allowed(&self.plugin, Permission::Sharing) {
         return Vec::new();
      }
      crate::platform().map_or_else(Vec::new, |platform| {
         platform
            .screens()
            .into_iter()
            .map(|(id, name)| Screen { id, name })
            .collect()
      })
   }

   fn front_window(&mut self) -> Option<String> {
      if !allowed(&self.plugin, Permission::Sharing) {
         return None;
      }
      crate::platform()?.front_window()
   }
}

impl<T: Send> sharing::HostWithStore<T> for HasSelf<Guest> {
   async fn start(accessor: &Accessor<T, Self>, source: String) -> Result<(), SharingError> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Sharing) {
         return Err(SharingError::Refused);
      }
      let platform = crate::platform().ok_or(SharingError::NotOnThisPlatform)?;
      off_thread(&plugin, move || platform.share_screen(&source))
         .await
         .ok_or(SharingError::Failed)?
         .map_err(Into::into)
   }

   async fn stop(accessor: &Accessor<T, Self>, key: String) -> Result<(), SharingError> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Sharing) {
         return Err(SharingError::Refused);
      }
      let platform = crate::platform().ok_or(SharingError::NotOnThisPlatform)?;
      off_thread(&plugin, move || platform.stop_sharing(&key))
         .await
         .ok_or(SharingError::Failed)?
         .map_err(Into::into)
   }
}
