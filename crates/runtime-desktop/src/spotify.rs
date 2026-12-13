use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
};

use phoenix_sigs::locate::{
   CodePatch,
   apply_all,
   spotify,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tweak {
   NoAutoPause,
   IdleActivity,
}

impl Tweak {
   const fn index(self) -> usize {
      match self {
         Self::NoAutoPause => 0,
         Self::IdleActivity => 1,
      }
   }
}

static PATCHES: [OnceLock<CodePatch>; 2] = [OnceLock::new(), OnceLock::new()];
static HOLDERS_PER_TWEAK: Mutex<[usize; 2]> = Mutex::new([0; 2]);

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   let found = [
      (
         Tweak::NoAutoPause,
         crate::located::get("spotify::auto_pause", || spotify::auto_pause(ix)),
      ),
      (
         Tweak::IdleActivity,
         crate::located::get("spotify::idle_activity", || spotify::idle_activity(ix)),
      ),
   ];
   for (tweak, patch) in found {
      match patch {
         Ok(patch) => {
            let _ = PATCHES[tweak.index()].set(patch);
         },
         Err(err) => log::warn!("spotify {tweak:?}: {err}, left as Discord ships it"),
      }
   }
}

pub fn ready(tweak: Tweak) -> bool {
   PATCHES[tweak.index()].get().is_some()
}

pub fn acquire(tweak: Tweak) -> bool {
   let Some(patch) = PATCHES[tweak.index()].get() else {
      return false;
   };
   let mut holders = HOLDERS_PER_TWEAK
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
   if holders[tweak.index()] == 0 && !write(tweak, patch, true) {
      return false;
   }
   holders[tweak.index()] += 1;
   true
}

pub fn release(tweak: Tweak) {
   let Some(patch) = PATCHES[tweak.index()].get() else {
      return;
   };
   let mut holders = HOLDERS_PER_TWEAK
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
   let held = &mut holders[tweak.index()];
   *held = held.saturating_sub(1);
   if *held == 0 {
      write(tweak, patch, false);
   }
   drop(holders);
}

fn write(tweak: Tweak, patch: &CodePatch, on: bool) -> bool {
   let Some(state) = phoenix_runtime::state() else {
      return false;
   };
   unsafe { apply_all(&state.image, std::slice::from_ref(patch), on) }
      .inspect_err(|err| log::error!("spotify {tweak:?}: {err}"))
      .is_ok()
}
