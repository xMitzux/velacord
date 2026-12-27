use std::{
   sync::{
      Mutex,
      PoisonError,
   },
   time::{
      Duration,
      Instant,
   },
};

use wasmtime::component::{
   Accessor,
   HasSelf,
};

use crate::{
   VoiceRefusal,
   permissions::Permission,
   wasm::{
      Guest,
      bindings::velacord::plugin::voice::{
         self,
         VoiceError,
      },
      calls::owner,
      media::allowed,
      session::off_thread,
   },
};

const JOIN_GAP: Duration = Duration::from_secs(3);

static LAST_JOIN: Mutex<Option<Instant>> = Mutex::new(None);

fn paced(now: Instant, last: &mut Option<Instant>) -> bool {
   if last.is_some_and(|before| now.duration_since(before) < JOIN_GAP) {
      return false;
   }
   *last = Some(now);
   true
}

impl voice::Host for Guest {}

impl<T: Send> voice::HostWithStore<T> for HasSelf<Guest> {
   async fn join(accessor: &Accessor<T, Self>, channel: u64) -> Result<(), VoiceError> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Voice) || channel == 0 {
         return Err(VoiceError::Refused);
      }
      let platform = crate::platform().ok_or(VoiceError::NotOnThisPlatform)?;
      if !paced(
         Instant::now(),
         &mut LAST_JOIN.lock().unwrap_or_else(PoisonError::into_inner),
      ) {
         return Err(VoiceError::TooFast);
      }
      off_thread(&plugin, move || {
         platform.join_voice(channel).map_err(|refusal| {
            match refusal {
               VoiceRefusal::NotOnThisPlatform => VoiceError::NotOnThisPlatform,
               VoiceRefusal::NotReady => VoiceError::NotReady,
               VoiceRefusal::Failed => VoiceError::Failed,
            }
         })
      })
      .await
      .ok_or(VoiceError::Failed)?
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn joins_keep_their_distance() {
      let start = Instant::now();
      let mut last = None;
      assert!(paced(start, &mut last));
      assert!(!paced(start + Duration::from_secs(2), &mut last));
      assert!(paced(start + JOIN_GAP, &mut last));
   }
}
