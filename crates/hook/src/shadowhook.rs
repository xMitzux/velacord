use std::{
   ffi::{
      CStr,
      c_void,
   },
   ptr::{
      self,
      NonNull,
   },
   sync::{
      OnceLock,
      atomic::AtomicPtr,
   },
};

use sunhook_sys::{
   SHADOWHOOK_MODE_UNIQUE,
   shadowhook_get_errno,
   shadowhook_hook_func_addr,
   shadowhook_init,
   shadowhook_to_errmsg,
   shadowhook_unhook,
};

use crate::{
   Error,
   Hook,
};

pub struct ShadowHook {
   stub:     NonNull<c_void>,
   target:   usize,
   original: NonNull<c_void>,
}

unsafe impl Send for ShadowHook {}
unsafe impl Sync for ShadowHook {}

fn errmsg(errno: i32) -> String {
   unsafe { CStr::from_ptr(shadowhook_to_errmsg(errno)) }
      .to_string_lossy()
      .into_owned()
}

pub fn init() -> Result<(), Error> {
   static INIT: OnceLock<i32> = OnceLock::new();

   let errno = *INIT.get_or_init(|| unsafe { shadowhook_init(SHADOWHOOK_MODE_UNIQUE, false) });

   if errno == 0 {
      Ok(())
   } else {
      Err(Error::Init {
         backend: "shadowhook",
         message: errmsg(errno),
      })
   }
}

impl ShadowHook {
   pub unsafe fn attach_into(
      target: NonNull<c_void>,
      detour: NonNull<c_void>,
      slot: &'static AtomicPtr<c_void>,
   ) -> Result<Self, Error> {
      unsafe { Self::hook(target, detour, slot.as_ptr()) }
   }

   unsafe fn hook(
      target: NonNull<c_void>,
      detour: NonNull<c_void>,
      slot: *mut *mut c_void,
   ) -> Result<Self, Error> {
      init()?;
      let stub = unsafe { shadowhook_hook_func_addr(target.as_ptr(), detour.as_ptr(), slot) };
      let attach_error = || {
         Error::Attach {
            backend: "shadowhook",
            target:  target.addr().get(),
            message: errmsg(unsafe { shadowhook_get_errno() }),
         }
      };
      let stub = NonNull::new(stub).ok_or_else(attach_error)?;
      let original = NonNull::new(unsafe { slot.read() }).ok_or_else(attach_error)?;
      Ok(Self {
         stub,
         target: target.addr().get(),
         original,
      })
   }
}

impl Hook for ShadowHook {
   unsafe fn attach(target: NonNull<c_void>, detour: NonNull<c_void>) -> Result<Self, Error> {
      let mut original = ptr::null_mut();
      unsafe { Self::hook(target, detour, &raw mut original) }
   }

   fn original(&self) -> NonNull<c_void> {
      self.original
   }

   unsafe fn detach(self) -> Result<(), Error> {
      if unsafe { shadowhook_unhook(self.stub.as_ptr()) } == 0 {
         return Ok(());
      }
      Err(Error::Detach {
         backend: "shadowhook",
         target:  self.target,
         message: errmsg(unsafe { shadowhook_get_errno() }),
      })
   }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[unsafe(no_mangle)]
unsafe extern "C" fn phoenix_strlcpy(
   into: *mut std::ffi::c_char,
   from: *const std::ffi::c_char,
   size: usize,
) -> usize {
   let length = unsafe { CStr::from_ptr(from) }.count_bytes();
   if let Some(room) = size.checked_sub(1) {
      let copied = length.min(room);
      unsafe {
         ptr::copy_nonoverlapping(from, into, copied);
         into.add(copied).write(0);
      }
   }
   length
}

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod tests {
   use super::phoenix_strlcpy;

   #[test]
   fn copies_like_strlcpy() {
      for (size, kept) in [(0, None), (1, Some(c"")), (4, Some(c"lib")), (16, Some(c"libc.so"))] {
         let mut into = [0x7f; 16];
         let length = unsafe { phoenix_strlcpy(into.as_mut_ptr(), c"libc.so".as_ptr(), size) };
         assert_eq!(length, 7);
         match kept {
            Some(kept) => {
               assert_eq!(unsafe { std::ffi::CStr::from_ptr(into.as_ptr()) }, kept);
            },
            None => assert_eq!(into, [0x7f; 16]),
         }
      }
   }
}
