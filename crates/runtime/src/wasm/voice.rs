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
   permissions::Permission,
   wasm::{
      Guest,
      bindings::velacord::api::calls,
      calls::owner,
      media::allowed,
      session::aside,
      trouble::{
         Trouble,
         platform,
      },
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

impl calls::Host for Guest {}

impl<T: Send> calls::HostWithStore<T> for HasSelf<Guest> {
   async fn join(accessor: &Accessor<T, Self>, channel: u64) -> Result<(), Trouble> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Voice) || channel == 0 {
         return Err(Trouble::NotAllowed);
      }
      let platform = platform()?;
      if !paced(
         Instant::now(),
         &mut LAST_JOIN.lock().unwrap_or_else(PoisonError::into_inner),
      ) {
         return Err(Trouble::TooSoon);
      }
      let joined = aside(&plugin, move || platform.enter_voice(channel)).await;
      Ok(joined.ok_or(Trouble::Failed)??)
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
