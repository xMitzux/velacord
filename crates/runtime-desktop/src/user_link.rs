use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
};

use phoenix_sigs::locate::{
   CodePatch,
   apply_all,
   user_link,
};

static PATCH: OnceLock<CodePatch> = OnceLock::new();
static HOLDERS: Mutex<usize> = Mutex::new(0);

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   match crate::located::get("user_link::open_unloaded_users", || {
      user_link::open_unloaded_users(ix)
   }) {
      Ok(patch) => {
         let _ = PATCH.set(patch);
      },
      Err(err) => log::warn!("unloaded users: {err}, their mentions stay unclickable"),
   }
}

pub fn acquire() -> bool {
   let Some(patch) = PATCH.get() else {
      return false;
   };
   let mut holders = HOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
   if *holders == 0 && !write(patch, true) {
      return false;
   }
   *holders += 1;
   true
}

pub fn release() {
   let Some(patch) = PATCH.get() else {
      return;
   };
   let mut holders = HOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
   *holders = holders.saturating_sub(1);
   if *holders == 0 {
      write(patch, false);
   }
   drop(holders);
}

fn write(patch: &CodePatch, on: bool) -> bool {
   let Some(state) = phoenix_runtime::state() else {
      return false;
   };
   unsafe { apply_all(&state.image, std::slice::from_ref(patch), on) }
      .inspect_err(|err| log::error!("unloaded users: {err}"))
      .is_ok()
}
