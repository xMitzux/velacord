use std::{
   ffi::c_void,
   ptr,
};

use super::on_wake;

type Work = extern "C" fn(*mut c_void);

unsafe extern "C" {
   static _dispatch_main_q: c_void;
   fn dispatch_time(from: u64, nanoseconds: i64) -> u64;
   fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: Work);
   fn dispatch_after_f(when: u64, queue: *const c_void, context: *mut c_void, work: Work);
}

pub struct Wake(());

impl Wake {
   pub fn new() -> Option<Self> {
      (unsafe { libc::pthread_main_np() } != 0).then_some(Self(()))
   }

   #[expect(
      clippy::unused_self,
      reason = "the wakes of all systems are called the same way"
   )]
   pub fn post(&self) -> bool {
      unsafe { dispatch_async_f(&raw const _dispatch_main_q, ptr::null_mut(), run) };
      true
   }

   #[expect(
      clippy::unused_self,
      reason = "the wakes of all systems are called the same way"
   )]
   pub fn later(&self) -> bool {
      const FROM_NOW: u64 = 0;
      const PAUSE_IN_NS: i64 = 10_000_000;

      unsafe {
         let when = dispatch_time(FROM_NOW, PAUSE_IN_NS);
         dispatch_after_f(when, &raw const _dispatch_main_q, ptr::null_mut(), run);
      }
      true
   }
}

extern "C" fn run(_: *mut c_void) {
   on_wake();
}
