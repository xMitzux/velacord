#![no_std]

use core::ffi::{
   CStr,
   c_char,
   c_int,
   c_void,
};

const ONE_HOOK_PER_ADDRESS: c_int = 1;

unsafe extern "C" {
   safe fn shadowhook_init(mode: c_int, debuggable: bool) -> c_int;
   safe fn shadowhook_get_errno() -> c_int;
   safe fn shadowhook_to_errmsg(errno: c_int) -> *const c_char;
   fn shadowhook_hook_func_addr(
      function: *mut c_void,
      replacement: *mut c_void,
      original: *mut *mut c_void,
   ) -> *mut c_void;
   fn shadowhook_unhook(hook: *mut c_void) -> c_int;
}

fn reason(errno: c_int) -> &'static CStr {
   unsafe { CStr::from_ptr(shadowhook_to_errmsg(errno)) }
}

pub fn start() -> Result<(), &'static CStr> {
   match shadowhook_init(ONE_HOOK_PER_ADDRESS, false) {
      0 => Ok(()),
      errno => Err(reason(errno)),
   }
}

pub unsafe fn hook(
   function: *mut c_void,
   replacement: *mut c_void,
   original: *mut *mut c_void,
) -> Result<*mut c_void, &'static CStr> {
   let hook = unsafe { shadowhook_hook_func_addr(function, replacement, original) };
   if hook.is_null() {
      Err(reason(shadowhook_get_errno()))
   } else {
      Ok(hook)
   }
}

pub unsafe fn unhook(hook: *mut c_void) -> Result<(), &'static CStr> {
   match unsafe { shadowhook_unhook(hook) } {
      0 => Ok(()),
      _ => Err(reason(shadowhook_get_errno())),
   }
}

#[cfg(any(test, all(target_os = "linux", target_env = "gnu")))]
#[unsafe(no_mangle)]
unsafe extern "C" fn phoenix_strlcpy(into: *mut c_char, from: *const c_char, room: usize) -> usize {
   let text = unsafe { CStr::from_ptr(from) }.to_bytes();
   if room > 0 {
      let kept = text.len().min(room - 1);
      unsafe {
         from.copy_to_nonoverlapping(into, kept);
         into.add(kept).write(0);
      }
   }
   text.len()
}

#[cfg(test)]
mod tests {
   use super::*;

   fn copied(room: usize) -> ([c_char; 9], usize) {
      let mut into = [9; 9];
      let length = unsafe { phoenix_strlcpy(into.as_mut_ptr(), c"libc.so".as_ptr(), room) };
      (into, length)
   }

   #[test]
   fn a_copy_never_leaves_its_room() {
      assert_eq!(copied(0), ([9; 9], 7));
      assert_eq!(copied(1), ([0, 9, 9, 9, 9, 9, 9, 9, 9], 7));
      let (into, length) = copied(4);
      assert_eq!(
         (unsafe { CStr::from_ptr(into.as_ptr()) }, length),
         (c"lib", 7)
      );
      assert_eq!(into[4..], [9; 5]);
      let (into, length) = copied(9);
      assert_eq!(
         (unsafe { CStr::from_ptr(into.as_ptr()) }, length),
         (c"libc.so", 7)
      );
   }
}
