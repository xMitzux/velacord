use std::ptr;

use windows_sys::{
   Win32::{
      Foundation::{
         HWND,
         LPARAM,
         LRESULT,
         WPARAM,
      },
      System::LibraryLoader::GetModuleHandleW,
      UI::WindowsAndMessaging::{
         CreateWindowExW,
         DefWindowProcW,
         HWND_MESSAGE,
         KillTimer,
         PostMessageW,
         RegisterClassW,
         SetTimer,
         WM_TIMER,
         WM_USER,
         WNDCLASSW,
      },
   },
   w,
};

use super::{
   WAKE,
   on_wake,
};

const DRAW: u32 = WM_USER + 0x42;
const AGAIN: usize = 1;

pub struct Wake(usize);

impl Wake {
   pub fn new() -> Option<Self> {
      let name = w!("VelacordRedraw");
      let window = unsafe {
         let module = GetModuleHandleW(ptr::null());
         let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module,
            lpszClassName: name,
            ..WNDCLASSW::default()
         };
         if RegisterClassW(&raw const class) == 0 {
            return None;
         }
         CreateWindowExW(
            0,
            name,
            ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            ptr::null_mut(),
            module,
            ptr::null(),
         )
      };
      (!window.is_null()).then(|| Self(window.expose_provenance()))
   }

   const fn window(&self) -> HWND {
      ptr::with_exposed_provenance_mut(self.0)
   }

   pub fn post(&self) -> bool {
      unsafe { PostMessageW(self.window(), DRAW, 0, 0) != 0 }
   }

   pub fn later(&self) -> bool {
      const PAUSE_IN_MS: u32 = 10;

      unsafe { SetTimer(self.window(), AGAIN, PAUSE_IN_MS, None) != 0 }
   }
}

unsafe extern "system" fn on_message(
   window: HWND,
   message: u32,
   wide: WPARAM,
   long: LPARAM,
) -> LRESULT {
   let is_ours = WAKE.get().is_some_and(|wake| wake.window() == window);
   match (message, wide) {
      (DRAW, _) if is_ours => {},
      (WM_TIMER, AGAIN) if is_ours => {
         unsafe { KillTimer(window, AGAIN) };
      },
      _ => return unsafe { DefWindowProcW(window, message, wide, long) },
   }
   on_wake();
   0
}
