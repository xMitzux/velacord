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

use crate::Error;

type Reason = &'static CStr;

const NO_WAY_BACK: Reason = c"it gave no way to call the original";

pub struct Inline {
   hook:     *mut c_void,
   target:   usize,
   original: NonNull<c_void>,
}

unsafe impl Send for Inline {}
unsafe impl Sync for Inline {}

pub struct Observed {
   pub(crate) addr: usize,
   pub(crate) hook: Inline,
}

impl Observed {
   #[must_use]
   pub const fn addr(&self) -> usize {
      self.addr
   }

   pub unsafe fn remove(self) -> Result<(), Error> {
      unsafe { self.hook.detach() }
   }
}

impl Inline {
   pub unsafe fn attach(target: NonNull<c_void>, detour: NonNull<c_void>) -> Result<Self, Error> {
      let mut original = ptr::null_mut();
      unsafe { Self::place(target, detour, &raw mut original) }
   }

   pub unsafe fn attach_into(
      target: NonNull<c_void>,
      detour: NonNull<c_void>,
      original: &'static AtomicPtr<c_void>,
   ) -> Result<Self, Error> {
      unsafe { Self::place(target, detour, original.as_ptr()) }
   }

   unsafe fn place(
      target: NonNull<c_void>,
      detour: NonNull<c_void>,
      original: *mut *mut c_void,
   ) -> Result<Self, Error> {
      static STARTED: OnceLock<Result<(), Reason>> = OnceLock::new();
      let failed = |reason: Reason| {
         Error::Attach { target: target.addr().get(), reason: words(reason) }
      };

      STARTED
         .get_or_init(shadowhook::start)
         .map_err(|reason| Error::Start { reason: reason.to_string_lossy().into_owned() })?;
      let hook = unsafe { shadowhook::hook(target.as_ptr(), detour.as_ptr(), original) }.map_err(failed)?;
      match NonNull::new(unsafe { original.read() }) {
         Some(original) => Ok(Self { hook, target: target.addr().get(), original }),
         None => {
            unsafe { shadowhook::unhook(hook) }.map_err(failed)?;
            Err(failed(NO_WAY_BACK))
         },
      }
   }

   #[must_use]
   pub const fn original(&self) -> NonNull<c_void> {
      self.original
   }

   pub unsafe fn detach(self) -> Result<(), Error> {
      let Self { hook, target, .. } = self;
      unsafe { shadowhook::unhook(hook) }.map_err(|reason| Error::Detach { target, reason: words(reason) })
   }
}

fn words(reason: Reason) -> String {
   format!("ShadowHook says {}", reason.to_string_lossy())
}

#[cfg(test)]
mod tests {
   use std::sync::atomic::{
      AtomicU32,
      Ordering,
   };

   use super::*;

   static CALLED: AtomicU32 = AtomicU32::new(0);
   static ORIGINAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

   type Sum = extern "C" fn(u32, u32) -> u32;

   #[inline(never)]
   extern "C" fn sum(left: u32, right: u32) -> u32 {
      let mut total = std::hint::black_box(left);
      for _ in 0..std::hint::black_box(right) {
         total = std::hint::black_box(total + 1);
      }
      total
   }

   extern "C" fn counted(left: u32, right: u32) -> u32 {
      CALLED.fetch_add(1, Ordering::Relaxed);
      let original: Sum = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
      original(left, right) + 100
   }

   #[test]
   fn a_hook_runs_the_detour_and_goes_away_again() {
      let call: Sum = std::hint::black_box(sum);
      let at = |function: Sum| NonNull::new(function as *mut c_void).unwrap();
      assert_eq!(call(2, 3), 5);

      let hook = unsafe { Inline::attach_into(at(sum), at(counted), &ORIGINAL) }.unwrap();
      assert_eq!((call(2, 3), CALLED.load(Ordering::Relaxed)), (105, 1));
      assert_eq!(hook.original().as_ptr(), ORIGINAL.load(Ordering::Acquire));
      let again = unsafe { Inline::attach_into(at(sum), at(counted), &ORIGINAL) };
      assert!(matches!(again, Err(Error::Attach { .. })), "one address takes one hook");

      unsafe { hook.detach() }.unwrap();
      assert_eq!((call(2, 3), CALLED.load(Ordering::Relaxed)), (5, 1));
   }
}
