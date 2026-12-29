use std::{
   ops::RangeInclusive,
   sync::Arc,
};

use wasmtime::component::{
   Accessor,
   HasSelf,
};

use crate::{
   Platform,
   RecordingRefusal,
   permissions::Permission,
   wasm::{
      Guest,
      Shared,
      bindings::velacord::api::replay::{
         Host,
         HostWithStore,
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

const SECONDS: RangeInclusive<u32> = 10..=300;

async fn record<R: Send + 'static>(
   plugin: &Arc<Shared>,
   work: impl FnOnce(&dyn Platform, &str) -> Result<R, RecordingRefusal> + Send + 'static,
) -> Result<R, Trouble> {
   if !allowed(plugin, Permission::Recording) {
      return Err(Trouble::NotAllowed);
   }
   let platform = platform()?;
   let name = plugin.name.clone();
   let done = aside(plugin, move || work(platform, &name)).await;
   Ok(done.ok_or(Trouble::Failed)??)
}

impl Host for Guest {
   fn folder(&mut self) -> String {
      if !allowed(&self.plugin, Permission::Recording) {
         return String::new();
      }
      crate::platform().map_or_else(String::new, |platform| platform.recordings_folder())
   }

   fn with_microphone(&mut self, on: bool) {
      if allowed(&self.plugin, Permission::Recording)
         && let Some(platform) = crate::platform()
      {
         platform.record_microphone(&self.plugin.name, on);
      }
   }
}

impl<T: Send> HostWithStore<T> for HasSelf<Guest> {
   async fn pick_folder(accessor: &Accessor<T, Self>) -> Result<String, Trouble> {
      record(&owner(accessor), |platform, _| {
         platform.pick_recordings_folder()
      })
      .await
   }

   async fn begin(
      accessor: &Accessor<T, Self>,
      seconds: u32,
      microphone: bool,
   ) -> Result<(), Trouble> {
      if !SECONDS.contains(&seconds) {
         return Err(Trouble::NotAllowed);
      }
      record(&owner(accessor), move |platform, name| {
         platform.start_recording(name, seconds, microphone)
      })
      .await
   }

   async fn keep(accessor: &Accessor<T, Self>) -> Result<String, Trouble> {
      record(&owner(accessor), |platform, name| {
         platform.save_recording(name)
      })
      .await
   }

   async fn end(accessor: &Accessor<T, Self>) {
      let plugin = owner(accessor);
      let Some(platform) = crate::platform() else {
         return;
      };
      let name = plugin.name.clone();
      if aside(&plugin, move || platform.stop_recording(&name))
         .await
         .is_none()
      {
         log::warn!("{}: stopping the recording was interrupted", plugin.name);
      }
   }
}
