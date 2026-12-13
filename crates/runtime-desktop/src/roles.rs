use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
};

use phoenix_sigs::locate::{
   CodePatch,
   apply_all,
   profile_roles,
};

static PATCHES: OnceLock<Vec<CodePatch>> = OnceLock::new();
static HOLDERS: Mutex<usize> = Mutex::new(0);

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   match crate::located::get("profile_roles::expand_roles", || {
      profile_roles::expand_roles(ix)
   }) {
      Ok(patches) => {
         let _ = PATCHES.set(patches);
      },
      Err(err) => log::warn!("profile roles: {err}, profile popouts keep their collapsed list"),
   }
}

pub fn acquire() -> bool {
   let Some(patches) = PATCHES.get() else {
      return false;
   };
   let mut holders = HOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
   if *holders == 0 && !write(patches, true) {
      return false;
   }
   *holders += 1;
   true
}

pub fn release() {
   let Some(patches) = PATCHES.get() else {
      return;
   };
   let mut holders = HOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
   *holders = holders.saturating_sub(1);
   if *holders == 0 {
      write(patches, false);
   }
   drop(holders);
}

fn write(patches: &[CodePatch], on: bool) -> bool {
   let Some(state) = phoenix_runtime::state() else {
      return false;
   };
   unsafe { apply_all(&state.image, patches, on) }
      .inspect_err(|err| log::error!("profile roles: {err}"))
      .is_ok()
}
