use std::{
   ffi::c_void,
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::StaffField as Field;

const STAFF: u64 = 1;

static LOCATED: OnceLock<Option<Field>> = OnceLock::new();
static LOGGED: AtomicBool = AtomicBool::new(false);

pub fn prepare(ix: &crate::located::LazyIndex<'_>) {
   LOCATED.get_or_init(|| locate(ix));
}

pub fn start(image: &'static Image<'static>) {
   LOCATED.get_or_init(|| locate(&crate::located::LazyIndex::new(image)));
}

fn locate(ix: &crate::located::LazyIndex<'_>) -> Option<Field> {
   let field = crate::located::get("locate::staff::staff", || {
      phoenix_sigs::locate::staff::staff(ix)
   })
   .inspect_err(|err| log::warn!("staff: {err}, leaving flag_override as is"))
   .ok()?
   .field;
   log::info!(
      "staff: located flag_override at tag={:#x} value={:#x}",
      field.tag,
      field.value
   );
   Some(field)
}

pub unsafe fn owner(state: *mut c_void, accounts: &[u64]) -> Option<u64> {
   let field = LOCATED.get().copied().flatten()?;
   if state.is_null() {
      return None;
   }
   let words = field.tag.min(field.value) / size_of::<u64>();
   let mut found = None;
   for word in 0..words {
      let value = unsafe { ptr::read(state.cast::<u64>().add(word)) };
      if accounts.contains(&value) {
         if found.is_some_and(|found| found != value) {
            return None;
         }
         found = Some(value);
      }
   }
   found
}

pub unsafe fn apply(state: *mut c_void) {
   let Some(Some(field)) = LOCATED.get() else {
      return;
   };
   if state.is_null() {
      return;
   }
   unsafe {
      let tag = state.byte_add(field.tag).cast::<u32>();
      let value = state.byte_add(field.value).cast::<u64>();
      if ptr::read(tag) > 1 {
         if !LOGGED.swap(true, Ordering::AcqRel) {
            log::warn!(
               "staff: flag_override's tag reads {}, leaving it",
               ptr::read(tag)
            );
         }
         return;
      }
      let had = ptr::read(tag) == 1;
      let current = if had { ptr::read(value) } else { 0 };
      let wanted = if phoenix_runtime::staff_enabled() {
         current | STAFF
      } else {
         current & !STAFF
      };
      if wanted == current {
         return;
      }
      ptr::write(value, wanted);
      ptr::write(tag, u32::from(wanted != 0));
   }
   if phoenix_runtime::staff_enabled() && !LOGGED.swap(true, Ordering::AcqRel) {
      log::info!("staff: unlocked (flag_override bit 0 set)");
   }
}
