use std::ffi::c_void;

use phoenix_hook::image::Image;

pub fn start(image: &'static Image<'static>) {
   imp::start(image);
}

#[cfg_attr(
   target_arch = "arm",
   allow(clippy::missing_const_for_fn, reason = "only the arm32 one is a no-op")
)]
pub unsafe fn apply(store: *mut c_void) {
   unsafe { imp::apply(store) };
}

#[cfg(target_arch = "aarch64")]
mod imp {
   use std::{
      ffi::c_void,
      ptr,
      sync::OnceLock,
   };

   use phoenix_hook::image::Image;
   use phoenix_sigs::{
      StaffField as Field,
      locate::staff,
   };

   const STAFF: u32 = 1;

   static LOCATED: OnceLock<Option<Field>> = OnceLock::new();

   pub fn start(image: &'static Image<'static>) {
      std::thread::spawn(move || {
         LOCATED.get_or_init(|| locate(image));
      });
   }

   fn locate(image: &'static Image<'static>) -> Option<Field> {
      crate::located::get("staff", image, true, staff::staff)
         .map(|staff| staff.field)
         .inspect_err(|err| log::warn!("staff: {err}, leaving flag_override as is"))
         .ok()
   }

   pub unsafe fn apply(state: *mut c_void) {
      let Some(Some(field)) = LOCATED.get() else {
         return;
      };
      unsafe {
         let tag = state.byte_add(field.tag).cast::<u32>();
         let value = state.byte_add(field.value).cast::<u32>();
         let had = ptr::read(tag) != 0;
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
         ptr::write(tag, u32::from(wanted != 0 || had));
      }
   }
}

#[cfg(target_arch = "arm")]
mod imp {
   use std::{
      ffi::{
         c_int,
         c_void,
      },
      ptr::NonNull,
      sync::OnceLock,
   };

   use phoenix_hook::{
      Hook,
      Inline,
      image::Image,
   };
   use phoenix_sigs::locate::staff;

   static HOOK: OnceLock<Option<Inline>> = OnceLock::new();

   pub fn start(image: &'static Image<'static>) {
      HOOK.get_or_init(|| hook(image));
   }

   pub const unsafe fn apply(_state: *mut c_void) {}

   fn hook(image: &'static Image<'static>) -> Option<Inline> {
      let target = crate::located::get("staff", image, true, staff::staff)
         .and_then(|staff| {
            staff
               .check
               .ok_or_else(|| "no staff check on armeabi-v7a".to_owned())
         })
         .inspect_err(|err| log::warn!("staff: {err}"))
         .ok()?;
      let target = NonNull::new((target | 1) as *mut c_void)?;
      let detour = NonNull::new(is_staff as *mut c_void)?;
      match unsafe { Inline::attach(target, detour) } {
         Ok(hook) => Some(hook),
         Err(err) => {
            log::warn!("staff: {err}");
            None
         },
      }
   }

   extern "C" fn is_staff(store: *const c_void, force: c_int) -> bool {
      if phoenix_runtime::staff_enabled() {
         return true;
      }
      let Some(hook) = HOOK.wait() else {
         return false;
      };
      let original: extern "C" fn(*const c_void, c_int) -> bool =
         unsafe { std::mem::transmute(hook.original().as_ptr()) };
      original(store, force)
   }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
mod imp {
   use std::ffi::c_void;

   use phoenix_hook::image::Image;

   pub fn start(_image: &'static Image<'static>) {}

   pub const unsafe fn apply(_state: *mut c_void) {}
}
