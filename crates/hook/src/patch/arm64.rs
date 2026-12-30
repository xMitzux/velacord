use std::{
   ffi::c_void,
   ptr,
   sync::atomic::AtomicPtr,
};

use super::{
   arm64_code as code,
   refused,
};
use crate::{
   Error,
   Inline,
   exec,
   image::Image,
};

#[repr(C)]
pub struct HeldRegs {
   pub x:   [u64; 9],
   pub ret: u64,
   pub v:   [u128; 8],
}

impl HeldRegs {
   #[must_use]
   pub const fn args(&self) -> [u64; 4] {
      let [first, second, third, fourth, ..] = self.x;
      [first, second, third, fourth]
   }
}

pub type Observer = extern "C" fn(ctx: usize, regs: &HeldRegs);

fn original_slot() -> &'static AtomicPtr<c_void> {
   Box::leak(Box::new(AtomicPtr::new(ptr::null_mut())))
}

pub fn observing(observer: Observer, ctx: usize) -> Option<(usize, &'static AtomicPtr<c_void>)> {
   let original = original_slot();
   let at = exec::store(&code::observing(observer as usize, ctx, ptr::from_ref(original).addr()))?;
   Some((at, original))
}

#[must_use]
pub fn calls_by_place(target: usize) -> Option<usize> {
   exec::store(&code::result_pointer_first(target))
}

#[must_use]
pub fn answers_by_place(detour: usize) -> Option<usize> {
   exec::store(&code::result_register_first(detour, None))
}

impl Image<'static> {
   pub unsafe fn redirect_call(&self, site: usize, _: &[u8], _: usize) -> Result<usize, Error> {
      Err(refused(site, "call sites are only hooked on x86-64"))
   }

   pub unsafe fn redirect_entry_else_calls(&self, addr: usize, detour: usize) -> Result<usize, Error> {
      let original = original_slot();
      let stub = exec::store(&code::with_fourth_argument(detour, ptr::from_ref(original).addr()));
      let stub = stub.ok_or_else(|| refused(addr, "no room is left for the stub"))?;
      let [target, stub] = self.ends(addr, stub)?;
      let hook = unsafe { Inline::attach_in(Some(self), target, stub, Some(original)) }?;
      Ok(hook.original().addr().get())
   }

   pub unsafe fn hook_wide_return(
      &self,
      addr: usize,
      detour: usize,
      result_arg: Option<u32>,
   ) -> Result<usize, Error> {
      unsafe { self.hook_with(addr, &code::result_register_first(detour, result_arg)) }
   }

   pub unsafe fn redirect_sret_entry(&self, addr: usize, detour: usize) -> Result<usize, Error> {
      unsafe { self.hook_with(addr, &code::result_register_first_of_nine(detour)) }
   }

   unsafe fn hook_with(&self, addr: usize, entry: &[u8]) -> Result<usize, Error> {
      let no_memory = || refused(addr, "there is no memory for the code around the call");
      let [target, entry] = self.ends(addr, exec::store(entry).ok_or_else(no_memory)?)?;
      let hook = unsafe { Inline::attach_in(Some(self), target, entry, None) }?;
      let Some(original) = calls_by_place(hook.original().addr().get()) else {
         unsafe { hook.detach() }?;
         return Err(no_memory());
      };
      Ok(original)
   }
}

#[cfg(test)]
mod tests {
   use std::mem::transmute;

   use super::*;

   #[derive(Clone, Copy, Debug, PartialEq, Eq)]
   #[repr(C)]
   struct Wide([u64; 8]);

   type Returns = extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> Wide;
   type Fills = extern "C" fn(*mut Wide, u64, u64, u64, u64, u64, u64, u64, u64) -> *mut Wide;

   extern "C" fn returns(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64, h: u64) -> Wide {
      Wide([a, b, c, d, e, f, g, h])
   }

   extern "C" fn fills(
      result: *mut Wide,
      a: u64,
      b: u64,
      c: u64,
      d: u64,
      e: u64,
      f: u64,
      g: u64,
      h: u64,
   ) -> *mut Wide {
      unsafe { result.write(Wide([h, g, f, e, d, c, b, a])) };
      result
   }

   #[test]
   fn results_cross_in_both_directions() {
      let caller = calls_by_place(returns as Returns as usize).unwrap();
      let caller: Fills = unsafe { transmute(caller) };
      let mut result = Wide([0; 8]);
      let same = caller(&raw mut result, 1, 2, 3, 4, 5, 6, 7, 8);
      assert_eq!((same, result), (&raw mut result, Wide([1, 2, 3, 4, 5, 6, 7, 8])));

      let entry = exec::store(&code::result_register_first_of_nine(fills as Fills as usize)).unwrap();
      let entry: Returns = unsafe { transmute(entry) };
      assert_eq!(entry(1, 2, 3, 4, 5, 6, 7, 8), Wide([8, 7, 6, 5, 4, 3, 2, 1]));
   }

   #[test]
   fn the_original_arrives_as_the_fourth_argument() {
      static SLOT: usize = 1000;
      extern "C" fn sum(a: usize, b: usize, c: usize, original: usize) -> usize {
         a + b * 10 + c * 100 + original
      }
      let stub = exec::store(&code::with_fourth_argument(sum as *const () as usize, (&raw const SLOT).addr()));
      let stub: extern "C" fn(usize, usize, usize) -> usize = unsafe { transmute(stub.unwrap()) };
      assert_eq!(stub(1, 2, 3), 1321);
   }
}
