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

use crate::{
   detour,
   located::{
      self,
      GUILD_AFK,
      LazyIndex,
   },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Timer {
   DmCall,
   GuildAfk,
}

impl FromStr for Timer {
   type Err = ();

   fn from_str(name: &str) -> Result<Self, ()> {
      [("dmCall", Self::DmCall), ("guildAfk", Self::GuildAfk)]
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
      if let Some(original) = unsafe { detour::hook(image, poll, own as usize, "call idle") } {
         self.original.store(original, Ordering::Release);
         log::info!("call idle: hooked @ {poll:#x}");
      }
   }
}

static ALONE_IN_DM: Countdown = Countdown::new();
static MOVE_TO_AFK: Countdown = Countdown::new();
static LEAVE_WHEN_AFK: Countdown = Countdown::new();

pub fn install_dm(image: &Image<'static>, ix: &LazyIndex<'_>) {
   match located::get("call_idle::dm_idle", || call_idle::dm_idle(ix)) {
      Ok(poll) => unsafe { ALONE_IN_DM.install(image, poll, alone_in_dm) },
      Err(err) => log::warn!("DM call idle: {err}, the timer stays"),
   }
}

pub fn install_guild_afk(image: &Image<'static>, ix: &LazyIndex<'_>) {
   match GUILD_AFK.get(ix) {
      Ok(found) => unsafe {
         MOVE_TO_AFK.install(image, found.move_poll, move_to_afk);
         LEAVE_WHEN_AFK.install(image, found.disconnect_poll, leave_when_afk);
      },
      Err(err) => log::warn!("guild AFK: {err}, the timers stay"),
   }
}

pub fn turn_off(off: impl IntoIterator<Item = Timer>) {
   let off = off.into_iter().collect::<Vec<_>>();
   ALONE_IN_DM.stop(off.contains(&Timer::DmCall));
   for countdown in [&MOVE_TO_AFK, &LEAVE_WHEN_AFK] {
      countdown.stop(off.contains(&Timer::GuildAfk));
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
      let poll = detour::function_at::<extern "C" fn() -> u8>(probe as *const () as usize);
      assert_eq!(poll(), 7);
      PROBE.stop(true);
      assert_eq!(poll(), 0);
      PROBE.stop(false);
      assert_eq!(poll(), 7);
   }

   #[test]
   fn timers_have_names() {
      assert!("dmCall".parse() == Ok(Timer::DmCall));
      assert!("guildAfk".parse() == Ok(Timer::GuildAfk));
      assert!("other".parse::<Timer>().is_err());
   }
}
