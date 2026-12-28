use std::{
   mem,
   panic::{
      self,
      AssertUnwindSafe,
   },
   sync::OnceLock,
};

use phoenix_hook::{
   Error,
   image::{
      Image,
      swap_words,
   },
};

pub const X86_CODE: bool = cfg!(target_arch = "x86_64");

pub fn guarded<T>(work: impl FnOnce() -> T) -> Option<T> {
   panic::catch_unwind(AssertUnwindSafe(work)).ok()
}

pub const fn function_at<F: Copy>(address: usize) -> F {
   const { assert!(mem::size_of::<F>() == mem::size_of::<usize>()) };
   unsafe { mem::transmute_copy(&address) }
}

pub const fn address_of<F: Copy>(function: F) -> usize {
   const { assert!(mem::size_of::<F>() == mem::size_of::<usize>()) };
   unsafe { mem::transmute_copy(&function) }
}

unsafe fn through_pointer(
   image: &Image<'static>,
   target: usize,
   detour: usize,
) -> Result<usize, Error> {
   #[cfg(arm64_desktop)]
   return unsafe { image.hook_sret_entry(target, detour, None) };
   #[cfg(not(arm64_desktop))]
   unsafe {
      image.hook_entry(target, detour)
   }
}

pub struct Original<F>(OnceLock<F>);

impl<F: Copy> Original<F> {
   pub const fn new() -> Self {
      Self(OnceLock::new())
   }

   pub fn known(&self) -> Option<F> {
      self.0.get().copied()
   }

   #[cfg(test)]
   pub fn stand_in(&self, function: F) {
      assert!(self.0.set(function).is_ok());
   }

   pub fn is_hooked(&self) -> bool {
      self.0.get().is_some()
   }

   pub fn function(&self) -> F {
      *self.0.wait()
   }

   pub unsafe fn at_entry(
      &self,
      image: &Image<'static>,
      target: usize,
      detour: F,
      what: &str,
   ) -> bool {
      self.keep(
         unsafe { image.hook_entry(target, address_of(detour)) },
         what,
      )
   }

   pub unsafe fn at_call(
      &self,
      image: &Image<'static>,
      site: usize,
      detour: F,
      what: &str,
   ) -> bool {
      self.keep(
         unsafe { image.hook_call(site, &[], address_of(detour)) },
         what,
      )
   }

   #[cfg(x86_desktop)]
   pub unsafe fn at_call_in<D: Copy>(
      &self,
      image: &Image<'static>,
      site: usize,
      island: &[u8],
      detour: D,
      what: &str,
   ) -> bool {
      self.keep(
         unsafe { image.hook_call(site, island, address_of(detour)) },
         what,
      )
   }

   pub unsafe fn at_builder(
      &self,
      image: &Image<'static>,
      target: usize,
      detour: F,
      what: &str,
   ) -> bool {
      self.keep(
         unsafe { through_pointer(image, target, address_of(detour)) },
         what,
      )
   }

   #[cfg(arm64_desktop)]
   pub unsafe fn at_builder_in<D: Copy>(
      &self,
      image: &Image<'static>,
      target: usize,
      argument: u32,
      detour: D,
      what: &str,
   ) -> bool {
      self.keep(
         unsafe { image.hook_sret_entry(target, address_of(detour), Some(argument)) },
         what,
      )
   }

   #[cfg(arm64_desktop)]
   pub unsafe fn at_full_builder(
      &self,
      image: &Image<'static>,
      target: usize,
      detour: F,
      what: &str,
   ) -> bool {
      self.keep(
         unsafe { image.hook_sret_entry_full(target, address_of(detour)) },
         what,
      )
   }

   pub unsafe fn at_slot(&self, slot: usize, detour: F, what: &str) -> bool {
      let replaced = unsafe { swap_words(&[(slot, address_of(detour))]) };
      self.keep(replaced.map(|before| before[0]), what)
   }

   fn keep(&self, hooked: Result<usize, Error>, what: &str) -> bool {
      match hooked {
         Ok(address) => {
            self.0.get_or_init(|| function_at(address));
            true
         },
         Err(err) => {
            log::warn!("{what}: {err}");
            false
         },
      }
   }
}

pub fn reported<F: Copy>(hooked: Result<usize, Error>, what: &str) -> Option<F> {
   let original = Original::new();
   original.keep(hooked, what);
   original.known()
}

pub unsafe fn hook<F: Copy>(
   image: &Image<'static>,
   target: usize,
   detour: usize,
   what: &str,
) -> Option<F> {
   reported(unsafe { image.hook_entry(target, detour) }, what)
}

pub unsafe fn hook_call<F: Copy>(
   image: &Image<'static>,
   site: usize,
   detour: usize,
   what: &str,
) -> Option<F> {
   reported(unsafe { image.hook_call(site, &[], detour) }, what)
}

pub unsafe fn hook_sret<F: Copy>(
   image: &Image<'static>,
   target: usize,
   detour: usize,
   what: &str,
) -> Option<F> {
   reported(unsafe { through_pointer(image, target, detour) }, what)
}

pub fn sret_wrap(address: usize) -> Result<usize, &'static str> {
   if X86_CODE {
      return Ok(address);
   }
   phoenix_hook::image::sret_caller(address).ok_or("no memory for sret caller thunk")
}

#[cfg(test)]
mod tests {
   use super::*;

   type Twice = extern "C" fn(u32) -> u32;

   extern "C" fn twice(value: u32) -> u32 {
      value * 2
   }

   extern "C" fn thrice(value: u32) -> u32 {
      value * 3
   }

   #[test]
   fn a_panic_ends_at_the_guard() {
      assert_eq!(guarded(|| 1), Some(1));
      assert_eq!(guarded(|| -> i32 { panic!("on purpose") }), None);
   }

   #[test]
   fn an_address_turns_back_into_its_function() {
      let same: Twice = function_at(address_of(twice as Twice));
      assert_eq!(same(21), 42);
   }

   #[test]
   fn the_first_original_stays() {
      let original = Original::<Twice>::new();
      assert!(!original.is_hooked());
      assert!(original.keep(Ok(address_of(twice as Twice)), "test"));
      assert!(original.keep(Ok(address_of(thrice as Twice)), "test"));
      assert_eq!((original.function())(2), 4);
   }

   #[test]
   fn a_slot_changes_and_remembers_what_it_held() {
      let mut table = [address_of(twice as Twice)];
      let slot = &raw mut table[0] as usize;
      let original = Original::<Twice>::new();
      assert!(unsafe { original.at_slot(slot, thrice, "test") });
      let now: Twice = function_at(unsafe { (slot as *const usize).read_volatile() });
      assert_eq!((original.function())(2), 4);
      assert_eq!(now(2), 6);
   }

   #[test]
   fn a_failed_hook_leaves_nothing_behind() {
      let original = Original::<Twice>::new();
      assert!(!original.keep(Err(Error::Unmapped { addr: 0x10 }), "test"));
      assert!(original.known().is_none());
   }
}
