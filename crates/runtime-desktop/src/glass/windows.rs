use std::{
   mem,
   sync::{
      Mutex,
      OnceLock,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::Sight;
use windows_sys::{
   Win32::{
      Foundation::HWND,
      System::LibraryLoader::{
         GetModuleHandleA,
         GetProcAddress,
      },
      UI::WindowsAndMessaging::{
         GW_OWNER,
         GWL_EXSTYLE,
         GetWindow,
         GetWindowLongPtrW,
         WS_EX_NOREDIRECTIONBITMAP,
         WS_EX_TOOLWINDOW,
      },
   },
   core::BOOL,
   s,
};

use crate::{
   os,
   switches::locked,
};

const ACCENT: u32 = 19;
const NOTHING: u32 = 0;
const TRANSPARENT: u32 = 2;
const BLURRED: u32 = 3;
const ACRYLIC: u32 = 4;
const BARELY_BLACK: u32 = 0x0100_0000;
const OUR_COLOR: u32 = 2;
const LOOK_AGAIN: Duration = Duration::from_secs(1);

#[repr(C)]
#[derive(Default)]
struct Accent {
   state:     u32,
   flags:     u32,
   color:     u32,
   animation: u32,
}

#[repr(C)]
struct Wish {
   what:  u32,
   value: *mut Accent,
   size:  usize,
}

type Ask = unsafe extern "system" fn(HWND, *mut Wish) -> BOOL;

static DRESSED: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());

fn call() -> Option<Ask> {
   static CALL: OnceLock<Option<Ask>> = OnceLock::new();
   *CALL.get_or_init(|| {
      let library = unsafe { GetModuleHandleA(s!("user32.dll")) };
      if library.is_null() {
         return None;
      }
      let found = unsafe { GetProcAddress(library, s!("SetWindowCompositionAttribute")) }?;
      Some(unsafe { mem::transmute::<unsafe extern "system" fn() -> isize, Ask>(found) })
   })
}

pub fn can_show_desktop() -> bool {
   call().is_some()
}

const fn state_of(sight: Sight) -> u32 {
   match sight {
      Sight::Hidden => NOTHING,
      Sight::Clear => TRANSPARENT,
      Sight::Soft => BLURRED,
      Sight::Frosted => ACRYLIC,
   }
}

const fn is_kind_of_page(kind: usize) -> bool {
   kind & WS_EX_NOREDIRECTIONBITMAP as usize != 0 && kind & WS_EX_TOOLWINDOW as usize == 0
}

pub fn is_page(window: HWND) -> bool {
   let kind = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) }.cast_unsigned();
   os::belongs_to_discord(window)
      && is_kind_of_page(kind)
      && unsafe { GetWindow(window, GW_OWNER) }.is_null()
}

fn ask(call: Ask, window: HWND, state: u32) -> bool {
   let mut accent = Accent {
      state,
      flags: if state == TRANSPARENT { OUR_COLOR } else { 0 },
      color: BARELY_BLACK,
      ..Accent::default()
   };
   let mut wish = Wish {
      what:  ACCENT,
      value: &raw mut accent,
      size:  size_of::<Accent>(),
   };
   unsafe { call(window, &raw mut wish) != 0 }
}

pub fn follow(sight: Sight) {
   let Some(call) = call() else {
      return;
   };
   let state = state_of(sight);
   let mut dressed = locked(&DRESSED);
   let mut there = Vec::new();
   os::each_window(|window| {
      if !is_page(window) {
         return;
      }
      let known = window.expose_provenance();
      let before = dressed
         .iter()
         .find(|(held, _)| *held == known)
         .map_or(NOTHING, |(_, state)| *state);
      if before == state {
         there.push((known, state));
         return;
      }
      if ask(call, window, state) {
         log::info!("glass: the back of a window went from {before} to {state}");
         there.push((known, state));
      } else {
         log::warn!("glass: Windows keeps the back of a window");
         there.push((known, before));
      }
   });
   *dressed = there;
}

pub fn keep(sight: Sight) {
   static LOOKED: Mutex<Option<Instant>> = Mutex::new(None);
   let mut looked = locked(&LOOKED);
   if looked.is_some_and(|at| at.elapsed() < LOOK_AGAIN) {
      return;
   }
   *looked = Some(Instant::now());
   drop(looked);
   follow(sight);
}

#[cfg(test)]
mod tests {
   use super::is_kind_of_page;

   #[test]
   fn the_overlay_over_a_game_is_no_page() {
      assert!(is_kind_of_page(0x0024_0100));
      assert!(!is_kind_of_page(0x0828_00A8));
   }
}
