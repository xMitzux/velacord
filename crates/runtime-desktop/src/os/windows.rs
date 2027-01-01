use std::{
   ptr,
   sync::atomic::{
      AtomicU32,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::TapKeys;
use windows_sys::{
   Wdk::System::SystemServices::RtlGetVersion,
   Win32::{
      Foundation::{
         HWND,
         LPARAM,
      },
      Graphics::Gdi::InvalidateRect,
      System::SystemInformation::OSVERSIONINFOW,
      UI::{
         Input::KeyboardAndMouse::{
            GetAsyncKeyState,
            GetKeyState,
            VK_CONTROL,
            VK_LBUTTON,
            VK_RBUTTON,
            VK_SHIFT,
         },
         WindowsAndMessaging::{
            EnumWindows,
            GWLP_USERDATA,
            GetClassNameW,
            GetSystemMetrics,
            GetWindowLongPtrW,
            GetWindowThreadProcessId,
            IsHungAppWindow,
            IsIconic,
            IsWindowVisible,
            PostMessageW,
            SM_SWAPBUTTON,
            WM_USER,
         },
      },
   },
   core::BOOL,
};

use crate::{
   host::peek,
   located::LazyMap,
};

pub static FORCE_UPDATE_MESSAGE: AtomicU32 = AtomicU32::new(WM_USER + 5);

pub const fn install(_: &Image<'static>, _: &LazyMap<'_>) {}

pub fn is_own(window: HWND) -> bool {
   let mut owner = 0;
   unsafe { GetWindowThreadProcessId(window, &raw mut owner) };
   owner == std::process::id()
}

pub fn each_window<V: FnMut(HWND)>(mut visit: V) {
   unsafe extern "system" fn visitor<V: FnMut(HWND)>(window: HWND, visit: LPARAM) -> BOOL {
      if is_own(window) {
         let visit = ptr::with_exposed_provenance_mut::<V>(visit.cast_unsigned());
         unsafe { (*visit)(window) };
      }
      1
   }

   let visit = (&raw mut visit).expose_provenance().cast_signed();
   unsafe { EnumWindows(Some(visitor::<V>), visit) };
}

pub fn belongs_to_discord(window: HWND) -> bool {
   let mut name = [0; 32];
   let len = unsafe { GetClassNameW(window, name.as_mut_ptr(), 32) };
   let name = usize::try_from(len).ok().and_then(|len| name.get(..len));
   name.is_some_and(|name| name.iter().copied().eq("Zed::Window".encode_utf16()))
}

fn word_at(place: usize) -> Option<usize> {
   peek::<1>(place).map(|[word]| word)
}

pub fn state_of_window(window: HWND) -> Option<usize> {
   let used = |word: &usize| !matches!(*word, 0 | usize::MAX);
   let kept = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) };
   let state = word_at(kept.cast_unsigned()).filter(used)?;
   word_at(state).filter(used)?;
   Some(state)
}

fn validation(window: HWND, offset: usize) -> Option<usize> {
   word_at(state_of_window(window)?.checked_add(offset)?)
}

pub fn force_redraw(validation_offset: usize) {
   each_window(|window| {
      if unsafe { IsWindowVisible(window) == 0 || IsIconic(window) != 0 } {
         return;
      }
      let found = validation_offset != 0 && belongs_to_discord(window);
      let found = found.then(|| validation(window, validation_offset));
      if let Some(number) = found.flatten() {
         let message = FORCE_UPDATE_MESSAGE.load(Ordering::Acquire);
         unsafe { PostMessageW(window, message, number, 0) };
      } else {
         unsafe { InvalidateRect(window, ptr::null(), 0) };
      }
   });
}

pub fn hung() -> bool {
   let mut hung = false;
   each_window(|window| {
      hung |= unsafe { IsWindowVisible(window) != 0 && IsHungAppWindow(window) != 0 };
   });
   hung
}

const fn is_down(state: i16) -> bool {
   state < 0
}

pub fn modifiers_held() -> TapKeys {
   let held = |key: u16| is_down(unsafe { GetKeyState(key.into()) });
   TapKeys {
      ctrl:  held(VK_CONTROL),
      shift: held(VK_SHIFT),
   }
}

#[expect(
   clippy::unnecessary_wraps,
   reason = "Discord is not asked on every system"
)]
pub fn is_primary_down() -> Option<bool> {
   let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
   let button = if swapped { VK_RBUTTON } else { VK_LBUTTON };
   Some(is_down(unsafe { GetAsyncKeyState(button.into()) }))
}

pub fn system() -> String {
   let mut version = OSVERSIONINFOW::default();
   version.dwOSVersionInfoSize = u32::try_from(size_of_val(&version)).unwrap_or(0);
   unsafe { RtlGetVersion(&raw mut version) };
   format!(
      "Windows {}.{}.{}",
      version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
   )
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_system_names_its_version() {
      let system = system();
      let numbers = system.strip_prefix("Windows ").unwrap().split('.');
      let numbers = numbers
         .map(|part| part.parse::<u32>().unwrap())
         .collect::<Vec<_>>();
      assert_eq!(numbers.len(), 3);
      assert!(numbers[0] >= 10 && numbers[2] > 10_000, "{system}");
   }

   #[test]
   fn a_window_without_a_state_has_no_validation() {
      assert_eq!(validation(ptr::null_mut(), 8), None);
      assert!(!belongs_to_discord(ptr::null_mut()));
   }
}
