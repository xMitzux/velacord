#[cfg(arm64_desktop)] mod arm64;
#[cfg(any(arm64_desktop, test))] mod arm64_code;
#[cfg(x86_desktop)] mod x86;

use std::{
   ffi::c_void,
   ptr::NonNull,
};

#[cfg(arm64_desktop)]
pub use arm64::*;
#[cfg(x86_desktop)]
pub use x86::*;

use crate::{
   Error,
   Inline,
   HookWatch,
   image::Image,
};

fn refused(target: usize, reason: &str) -> Error {
   Error::Attach { target, reason: reason.to_owned() }
}

impl Image<'static> {
   fn ends(&self, addr: usize, detour: usize) -> Result<[NonNull<c_void>; 2], Error> {
      let known = |addr: usize, usable: bool| {
         let place = NonNull::new(addr as *mut c_void).filter(|_| usable);
         place.ok_or(Error::Unmapped { addr })
      };
      Ok([known(addr, self.is_made_of_code(addr))?, known(detour, true)?])
   }

   pub unsafe fn redirect_entry(&self, addr: usize, detour: usize) -> Result<usize, Error> {
      let [target, detour] = self.ends(addr, detour)?;
      let hook = unsafe { Inline::attach_in(Some(self), target, detour, None) }?;
      Ok(hook.original().addr().get())
   }
}

pub unsafe fn observe(
   image: &Image<'static>,
   addr: usize,
   observer: Observer,
   ctx: usize,
) -> Result<HookWatch, Error> {
   let (stub, original) = observing(observer, ctx).ok_or_else(|| refused(addr, "no room is left for the stub"))?;
   let [target, stub] = image.ends(addr, stub)?;
   let hook = unsafe { Inline::attach_in(Some(image), target, stub, Some(original)) }?;
   Ok(HookWatch { addr, hook })
}

#[cfg(test)]
mod tests {
   use std::{
      hint::black_box,
      sync::atomic::{
         AtomicU64,
         AtomicUsize,
         Ordering,
      },
   };

   use super::*;

   static SEEN: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

   #[inline(never)]
   extern "C" fn weigh(a: u64, b: f64, c: u64, d: f64) -> f64 {
      let mut total = black_box(b) * 10.0;
      for _ in 0..black_box(3) {
         total = black_box(total + d);
      }
      total + black_box((a + c) as f64)
   }

   extern "C" fn note(ctx: usize, regs: &HeldRegs) {
      let numbers = regs.args();
      for (slot, value) in SEEN.iter().zip([ctx as u64, numbers[0], numbers[1], numbers[2], regs.ret]) {
         slot.store(value, Ordering::Relaxed);
      }
      black_box((0..40).map(|at| f64::from(at) * 1.5).sum::<f64>());
   }

   fn own_image(at: usize) -> Image<'static> {
      let images = unsafe { Image::loaded() };
      images.into_iter().find(|image| image.is_made_of_code(at)).unwrap()
   }

   #[test]
   fn an_observer_sees_the_arguments_and_changes_nothing() {
      let call = black_box(weigh as extern "C" fn(u64, f64, u64, f64) -> f64);
      let expected = call(3, 2.5, 4, 0.25);
      let image = own_image(call as usize);
      let observed = unsafe { observe(&image, call as usize, note, 0xC0DE) }.unwrap();
      assert_eq!(call(3, 2.5, 4, 0.25), expected);
      let seen: Vec<u64> = SEEN.iter().map(|slot| slot.load(Ordering::Relaxed)).collect();
      let second = if cfg!(windows) && cfg!(target_arch = "x86_64") { seen[3] } else { seen[2] };
      assert_eq!((seen[0], seen[1], second), (0xC0DE, 3, 4));
      assert!(image.is_made_of_code(seen[4] as usize), "the return address is in this program");
      assert_eq!(observed.addr(), call as usize);

      unsafe { observed.remove() }.unwrap();
      SEEN[0].store(0, Ordering::Relaxed);
      assert_eq!((call(3, 2.5, 4, 0.25), SEEN[0].load(Ordering::Relaxed)), (expected, 0));
   }

   #[test]
   fn an_entry_hook_hands_out_the_original() {
      static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
      type Triple = extern "C" fn(u32) -> u32;

      #[inline(never)]
      extern "C" fn triple(value: u32) -> u32 {
         let mut total = 0;
         for _ in 0..black_box(3) {
            total = black_box(total + value);
         }
         total
      }
      extern "C" fn plus_one(value: u32) -> u32 {
         let original: Triple = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
         original(value) + 1
      }

      let call = black_box(triple as Triple);
      let image = own_image(call as usize);
      let original = unsafe { image.redirect_entry(call as usize, plus_one as *const () as usize) }.unwrap();
      ORIGINAL.store(original, Ordering::Release);
      assert_eq!(call(5), 16);
      assert!(matches!(unsafe { image.redirect_entry(0x10, call as usize) }, Err(Error::Unmapped { addr: 0x10 })));
   }
}
