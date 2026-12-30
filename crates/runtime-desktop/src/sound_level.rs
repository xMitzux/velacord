use std::{
   ptr,
   sync::atomic::{
      AtomicPtr,
      AtomicU32,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::sounds;

use crate::located::{
   self,
   LazyMap,
   OrWarn,
};

const LOUD: u32 = 1.0_f32.to_bits();

static SHARE: AtomicU32 = AtomicU32::new(LOUD);
static PLAY: AtomicPtr<()> = AtomicPtr::new(ptr::null_mut());

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let play = located::get("sounds::play", || sounds::play(ix));
   let without = "Discord's sounds stay as loud as they are";
   let Some(play) = play.or_warn("sound volume", without) else {
      return;
   };
   let hooked = unsafe { image.redirect_entry(play, quieter as *const () as usize) };
   if let Some(original) = hooked.or_warn("sound volume", "") {
      PLAY.store(
         ptr::with_exposed_provenance_mut(original),
         Ordering::Release,
      );
      log::info!("sound volume: following it at {play:#x}");
   }
}

pub fn ready() -> bool {
   !PLAY.load(Ordering::Acquire).is_null()
}

fn share(percents: impl IntoIterator<Item = u8>) -> f32 {
   let quietest = percents.into_iter().fold(100, u8::min);
   f32::from(quietest) / 100.0
}

pub fn set(percents: impl IntoIterator<Item = u8>) {
   SHARE.store(share(percents).to_bits(), Ordering::Release);
}

#[cfg(target_arch = "x86_64")]
macro_rules! quieter {
   ($volume:literal) => {
      #[unsafe(naked)]
      extern "C" fn quieter() {
         core::arch::naked_asm!(
            concat!("mulss ", $volume, ", dword ptr [rip + {share}]"),
            "mov rax, qword ptr [rip + {play}]",
            "jmp rax",
            share = sym SHARE,
            play = sym PLAY,
         );
      }
   };
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
extern "C" fn quieter() {
   core::arch::naked_asm!(
      #[cfg(target_os = "macos")]
      "adrp x16, {share}@PAGE",
      #[cfg(target_os = "macos")]
      "ldr s17, [x16, {share}@PAGEOFF]",
      #[cfg(target_os = "macos")]
      "adrp x16, {play}@PAGE",
      #[cfg(target_os = "macos")]
      "ldr x16, [x16, {play}@PAGEOFF]",
      #[cfg(not(target_os = "macos"))]
      "adrp x16, {share}",
      #[cfg(not(target_os = "macos"))]
      "ldr s17, [x16, :lo12:{share}]",
      #[cfg(not(target_os = "macos"))]
      "adrp x16, {play}",
      #[cfg(not(target_os = "macos"))]
      "ldr x16, [x16, :lo12:{play}]",
      "fmul s0, s0, s17",
      "br x16",
      share = sym SHARE,
      play = sym PLAY,
   );
}

#[cfg(all(windows, target_arch = "x86_64"))]
quieter!("xmm3");
#[cfg(all(not(windows), target_arch = "x86_64"))]
quieter!("xmm0");

#[cfg(test)]
mod tests {
   use super::share;

   #[test]
   fn the_quietest_wish_wins() {
      assert!((share([80, 30, 55]) - 0.3).abs() < f32::EPSILON);
      assert!((share([]) - 1.0).abs() < f32::EPSILON);
      assert!((share([250]) - 1.0).abs() < f32::EPSILON);
      assert!(share([0]).abs() < f32::EPSILON);
   }
}
