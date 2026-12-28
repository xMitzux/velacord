use std::{
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   StaffField,
   locate::staff,
};

use crate::{
   located::{
      self,
      LazyIndex,
   },
   switches::Flag,
};

const STAFF: u64 = 1;

static FLAGS: OnceLock<Option<StaffField>> = OnceLock::new();
static SAID: Flag = Flag::off();

pub fn prepare(ix: &LazyIndex<'_>) {
   FLAGS.get_or_init(|| {
      match located::get("locate::staff::staff", || staff::staff(ix)) {
         Ok(found) => {
            log::info!(
               "staff: flags at {:#x}, set at {:#x}",
               found.field.value,
               found.field.tag
            );
            Some(found.field)
         },
         Err(err) => {
            log::warn!("staff: {err}, Discord's own flags stay");
            None
         },
      }
   });
}

pub fn start(image: &'static Image<'static>) {
   if FLAGS.get().is_none() {
      prepare(&LazyIndex::new(image));
   }
}

fn located() -> Option<StaffField> {
   *FLAGS.get()?
}

pub unsafe fn owner(state: *mut c_void, accounts: &[u64]) -> Option<u64> {
   let field = located().filter(|_| !state.is_null())?;
   let words = field.tag.min(field.value) / size_of::<u64>();
   let before = unsafe { std::slice::from_raw_parts(state.cast::<u64>(), words) };
   let mut known = before.iter().filter(|word| accounts.contains(word));
   let first = known.next()?;
   known.all(|other| other == first).then_some(*first)
}

pub unsafe fn apply(state: *mut c_void) {
   if let Some(field) = located()
      && !state.is_null()
   {
      let wanted = phoenix_runtime::staff_enabled();
      match unsafe { set(state, &field, wanted) } {
         Ok(changed) if changed && wanted && SAID.turn(true) => log::info!("staff: unlocked"),
         Err(tag) if SAID.turn(true) => log::warn!("staff: unexpected value {tag}, left alone"),
         _ => {},
      }
   }
}

unsafe fn set(state: *mut c_void, field: &StaffField, wanted: bool) -> Result<bool, u32> {
   let (is_set, flags) = unsafe {
      (
         &mut *state.byte_add(field.tag).cast::<u32>(),
         &mut *state.byte_add(field.value).cast::<u64>(),
      )
   };
   let current = match *is_set {
      0 => 0,
      1 => *flags,
      other => return Err(other),
   };
   let next = if wanted {
      current | STAFF
   } else {
      current & !STAFF
   };
   if next == current {
      return Ok(false);
   }
   *flags = next;
   *is_set = u32::from(next != 0);
   Ok(true)
}

#[cfg(test)]
mod tests {
   use super::*;

   const FIELD: StaffField = StaffField {
      tag:   16,
      value: 24,
   };

   fn run(mut state: [u64; 4], wanted: bool) -> (Result<bool, u32>, [u64; 4]) {
      let result = unsafe { set(state.as_mut_ptr().cast(), &FIELD, wanted) };
      (result, state)
   }

   #[test]
   fn only_the_staff_bit_changes() {
      assert_eq!(run([5, 6, 0, 99], true), (Ok(true), [5, 6, 1, 1]));
      assert_eq!(run([5, 6, 1, 8], true), (Ok(true), [5, 6, 1, 9]));
      assert_eq!(run([5, 6, 1, 9], false), (Ok(true), [5, 6, 1, 8]));
      assert_eq!(run([5, 6, 1, 1], false), (Ok(true), [5, 6, 0, 0]));
   }

   #[test]
   fn nothing_to_do_writes_nothing() {
      assert_eq!(run([5, 6, 1, 1], true), (Ok(false), [5, 6, 1, 1]));
      assert_eq!(run([5, 6, 0, 99], false), (Ok(false), [5, 6, 0, 99]));
      assert_eq!(run([5, 6, 7, 99], true), (Err(7), [5, 6, 7, 99]));
   }
}
