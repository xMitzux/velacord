use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
};

use phoenix_sigs::locate::{
   CodePatch,
   apply_all,
   forward,
};

static PATCH: OnceLock<CodePatch> = OnceLock::new();
static HOLDERS: Mutex<usize> = Mutex::new(0);

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   match crate::located::get("forward::stay_after_forward", || {
      forward::stay_after_forward(ix)
   }) {
      Ok(patch) => {
         let _ = PATCH.set(patch);
      },
      Err(err) => log::warn!("stay after forward: {err}, forwards open their channel"),
   }
}

pub fn ready() -> bool {
   PATCH.get().is_some()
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
      .inspect_err(|err| log::error!("stay after forward: {err}"))
      .is_ok()
}
