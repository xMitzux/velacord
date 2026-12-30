#[cfg(target_os = "linux")]
use std::sync::atomic::AtomicPtr;
use std::{
   ffi::{
      CStr,
      c_void,
   },
   mem,
   ptr::NonNull,
};

#[cfg(target_os = "linux")]
use phoenix_hook::{
   Error,
   Inline,
};

pub struct Library(NonNull<c_void>);

impl Library {
   pub fn open(name: &CStr) -> Option<Self> {
      NonNull::new(unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) }).map(Self)
   }

   pub unsafe fn get<'a, F: Copy>(&self, name: &'a CStr) -> Result<F, &'a CStr> {
      const { assert!(size_of::<F>() == size_of::<NonNull<c_void>>()) };
      match NonNull::new(unsafe { libc::dlsym(self.0.as_ptr(), name.as_ptr()) }) {
         Some(place) => Ok(unsafe { mem::transmute_copy(&place) }),
         None => Err(name),
      }
   }

   #[cfg(target_os = "linux")]
   pub unsafe fn hook(
      &self,
      name: &CStr,
      detour: *const (),
      original: &'static AtomicPtr<c_void>,
   ) -> Result<(), Option<Error>> {
      let target = unsafe { self.get::<NonNull<c_void>>(name) }.map_err(|_| None)?;
      let detour = NonNull::new(detour.cast_mut().cast()).ok_or(None)?;
      let hooked = unsafe { Inline::attach_within(target, detour, original) };
      hooked.map(drop).map_err(Some)
   }
}
