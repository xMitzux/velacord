use wasmtime::component::{
   Accessor,
   HasSelf,
};

use crate::{
   RecordingRefusal,
   permissions::Permission,
   wasm::{
      Guest,
      bindings::velacord::plugin::recording::{
         self,
         RecordingError,
      },
      calls::owner,
      media::allowed,
      session::off_thread,
   },
};

const SECONDS: std::ops::RangeInclusive<u32> = 10..=300;

impl From<RecordingRefusal> for RecordingError {
   fn from(refusal: RecordingRefusal) -> Self {
      match refusal {
         RecordingRefusal::NotOnThisPlatform => Self::NotOnThisPlatform,
         RecordingRefusal::Busy => Self::Busy,
         RecordingRefusal::NothingYet => Self::NothingYet,
         RecordingRefusal::Failed => Self::Failed,
      }
   }
}

impl recording::Host for Guest {
   fn set_microphone(&mut self, on: bool) {
      if !allowed(&self.plugin, Permission::Recording) {
         return;
      }
      if let Some(platform) = crate::platform() {
         platform.record_microphone(&self.plugin.name, on);
      }
   }

   fn folder(&mut self) -> String {
      if !allowed(&self.plugin, Permission::Recording) {
         return String::new();
      }
      crate::platform().map_or_else(String::new, |platform| platform.recordings_folder())
   }
}

impl<T: Send> recording::HostWithStore<T> for HasSelf<Guest> {
   async fn start(
      accessor: &Accessor<T, Self>,
      seconds: u32,
      microphone: bool,
   ) -> Result<(), RecordingError> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Recording) || !SECONDS.contains(&seconds) {
         return Err(RecordingError::Refused);
      }
      let platform = crate::platform().ok_or(RecordingError::NotOnThisPlatform)?;
      let name = plugin.name.clone();
      off_thread(&plugin, move || {
         platform.start_recording(&name, seconds, microphone)
      })
      .await
      .ok_or(RecordingError::Failed)?
      .map_err(Into::into)
   }

   async fn save(accessor: &Accessor<T, Self>) -> Result<String, RecordingError> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Recording) {
         return Err(RecordingError::Refused);
      }
      let platform = crate::platform().ok_or(RecordingError::NotOnThisPlatform)?;
      let name = plugin.name.clone();
      off_thread(&plugin, move || platform.save_recording(&name))
         .await
         .ok_or(RecordingError::Failed)?
         .map_err(Into::into)
   }

   async fn choose_folder(accessor: &Accessor<T, Self>) -> Result<String, RecordingError> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Recording) {
         return Err(RecordingError::Refused);
      }
      let platform = crate::platform().ok_or(RecordingError::NotOnThisPlatform)?;
      off_thread(&plugin, move || platform.pick_recordings_folder())
         .await
         .ok_or(RecordingError::Failed)?
         .map_err(Into::into)
   }

   async fn stop(accessor: &Accessor<T, Self>) {
      let plugin = owner(accessor);
      let Some(platform) = crate::platform() else {
         return;
      };
      let name = plugin.name.clone();
      if off_thread(&plugin, move || platform.stop_recording(&name))
         .await
         .is_none()
      {
         log::warn!("{}: stopping the recording was interrupted", plugin.name);
      }
   }
}
