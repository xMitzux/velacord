use std::{
   mem::offset_of,
   str::FromStr,
   sync::atomic::{
      AtomicBool,
      AtomicUsize,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::call_idle;

use crate::located::{
   self,
   GUILD_AFK,
   LazyMap,
   OrWarn,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Timer {
   DmCall,
   ServerAfk,
}

impl FromStr for Timer {
   type Err = ();

   fn from_str(name: &str) -> Result<Self, ()> {
      [("dmCall", Self::DmCall), ("guildAfk", Self::ServerAfk)]
         .into_iter()
         .find_map(|(known, timer)| (known == name).then_some(timer))
         .ok_or(())
   }
}

#[repr(C)]
struct Countdown {
   original: AtomicUsize,
   stopped:  AtomicBool,
}

impl Countdown {
   const fn new() -> Self {
      Self {
         original: AtomicUsize::new(0),
         stopped:  AtomicBool::new(false),
      }
   }

   fn stop(&self, stopped: bool) {
      self.stopped.store(stopped, Ordering::Release);
   }

   unsafe fn install(&self, image: &Image<'static>, poll: usize, own: extern "C" fn()) {
      let hooked = unsafe { image.redirect_entry(poll, own as usize) };
      if let Some(original) = hooked.or_warn("call idle", "") {
         self.original.store(original, Ordering::Release);
         log::info!("call timer: following it at {poll:#x}");
      }
   }
}

static ALONE_IN_DM: Countdown = Countdown::new();
static MOVE_TO_AFK: Countdown = Countdown::new();
static LEAVE_WHEN_AFK: Countdown = Countdown::new();

pub fn hook_direct(image: &Image<'static>, ix: &LazyMap<'_>) {
   match located::get("call_idle::direct_call_idle", || {
      call_idle::direct_call_idle(ix)
   }) {
      Ok(poll) => unsafe { ALONE_IN_DM.install(image, poll, alone_in_dm) },
      Err(err) => log::warn!("call timer: {err}, Discord still hangs up on its own"),
   }
}

pub fn hook_server_idle(image: &Image<'static>, ix: &LazyMap<'_>) {
   match GUILD_AFK.get(ix) {
      Ok(found) => unsafe {
         MOVE_TO_AFK.install(image, found.move_check, move_to_afk);
         LEAVE_WHEN_AFK.install(image, found.leave_check, leave_when_afk);
      },
      Err(err) => log::warn!("away channel: {err}, Discord still moves you"),
   }
}

pub fn switch_away(off: impl IntoIterator<Item = Timer>) {
   let off = off.into_iter().collect::<Vec<_>>();
   ALONE_IN_DM.stop(off.contains(&Timer::DmCall));
   for countdown in [&MOVE_TO_AFK, &LEAVE_WHEN_AFK] {
      countdown.stop(off.contains(&Timer::ServerAfk));
   }
}

#[cfg(target_arch = "x86_64")]
macro_rules! polls {
   ($($own:ident => $countdown:ident;)+) => {$(
      #[unsafe(naked)]
      extern "C" fn $own() {
         core::arch::naked_asm!(
            "test byte ptr [rip + {countdown} + {stopped}], 1",
            "jnz 3f",
            "jmp qword ptr [rip + {countdown} + {original}]",
            "3:",
            "xor eax, eax",
            "ret",
            countdown = sym $countdown,
            stopped = const offset_of!(Countdown, stopped),
            original = const offset_of!(Countdown, original),
         );
      }
   )+};
}

#[cfg(target_arch = "aarch64")]
macro_rules! polls {
   ($($own:ident => $countdown:ident;)+) => {$(
      #[unsafe(naked)]
      extern "C" fn $own() {
         core::arch::naked_asm!(
            #[cfg(target_os = "macos")]
            "adrp x16, {countdown}@PAGE",
            #[cfg(target_os = "macos")]
            "add x16, x16, {countdown}@PAGEOFF",
            #[cfg(not(target_os = "macos"))]
            "adrp x16, {countdown}",
            #[cfg(not(target_os = "macos"))]
            "add x16, x16, :lo12:{countdown}",
            "ldrb w17, [x16, {stopped}]",
            "cbnz w17, 3f",
            "ldr x16, [x16, {original}]",
            "br x16",
            "3:",
            "mov w0, wzr",
            "ret",
            countdown = sym $countdown,
            stopped = const offset_of!(Countdown, stopped),
            original = const offset_of!(Countdown, original),
         );
      }
   )+};
}

polls! {
   alone_in_dm => ALONE_IN_DM;
   move_to_afk => MOVE_TO_AFK;
   leave_when_afk => LEAVE_WHEN_AFK;
}

#[cfg(test)]
mod tests {
   use super::*;

   static PROBE: Countdown = Countdown::new();

   polls! { probe => PROBE; }

   extern "C" fn seven() -> u8 {
      7
   }

   #[test]
   fn a_stopped_countdown_never_reaches_discord() {
      PROBE
         .original
         .store(seven as *const () as usize, Ordering::Release);
      let poll = crate::detour::function_at::<extern "C" fn() -> u8>(probe as *const () as usize);
      assert_eq!(poll(), 7);
      PROBE.stop(true);
      assert_eq!(poll(), 0);
      PROBE.stop(false);
      assert_eq!(poll(), 7);
   }

   #[test]
   fn timers_have_names() {
      assert!("dmCall".parse() == Ok(Timer::DmCall));
      assert!("guildAfk".parse() == Ok(Timer::ServerAfk));
      assert!("other".parse::<Timer>().is_err());
   }
}
