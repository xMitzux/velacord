use std::ptr;

use windows_sys::{
   Win32::{
      Foundation::{
         HWND,
         LPARAM,
         LRESULT,
         RECT,
         WPARAM,
      },
      System::Threading::GetCurrentProcessId,
      UI::{
         Input::KeyboardAndMouse::{
            GetKeyState,
            VIRTUAL_KEY,
            VK_CONTROL,
            VK_F1,
            VK_LCONTROL,
            VK_LMENU,
            VK_MENU,
            VK_RCONTROL,
            VK_RMENU,
            VK_SHIFT,
            VK_X,
         },
         WindowsAndMessaging::{
            CallNextHookEx,
            EnumWindows,
            GetClientRect,
            GetWindowThreadProcessId,
            HC_ACTION,
            IsWindowVisible,
            MSG,
            PM_REMOVE,
            SetWindowsHookExW,
            WH_GETMESSAGE,
            WM_KEYDOWN,
            WM_NULL,
            WM_SYSKEYDOWN,
         },
      },
   },
   core::BOOL,
};

use crate::{
   Shortcut,
   keys,
   tray,
};

const SMALLEST: (i32, i32) = (300, 200);
const HELD_DOWN: LPARAM = 1 << 30;

struct Search {
   not:   HWND,
   found: HWND,
}

fn down(key: VIRTUAL_KEY) -> bool {
   unsafe { GetKeyState(i32::from(key)) < 0 }
}

#[must_use]
pub fn is_alt_gr_pressed() -> bool {
   down(VK_RMENU) && down(VK_LCONTROL) && !down(VK_LMENU) && !down(VK_RCONTROL)
}

pub fn listen(not: HWND) -> bool {
   let mut search = Search {
      not,
      found: ptr::null_mut(),
   };
   unsafe {
      EnumWindows(Some(look_at), (&raw mut search) as LPARAM);
      if search.found.is_null() {
         return false;
      }
      let thread = GetWindowThreadProcessId(search.found, ptr::null_mut());
      thread != 0
         && !SetWindowsHookExW(WH_GETMESSAGE, Some(on_message), ptr::null_mut(), thread).is_null()
   }
}

unsafe extern "system" fn look_at(window: HWND, search: LPARAM) -> BOOL {
   let search = unsafe { &mut *(search as *mut Search) };
   let is_discord = window != search.not && unsafe { is_big_window_of_ours(window) };
   if is_discord {
      search.found = window;
   }
   BOOL::from(!is_discord)
}

unsafe fn is_big_window_of_ours(window: HWND) -> bool {
   let (mut process, mut inside) = (0, RECT::default());
   unsafe {
      GetWindowThreadProcessId(window, &raw mut process);
      process == GetCurrentProcessId()
         && IsWindowVisible(window) != 0
         && GetClientRect(window, &raw mut inside) != 0
         && inside.right - inside.left >= SMALLEST.0
         && inside.bottom - inside.top >= SMALLEST.1
   }
}

unsafe extern "system" fn on_message(code: i32, removed: WPARAM, message: LPARAM) -> LRESULT {
   if code == HC_ACTION as i32 && removed == PM_REMOVE as WPARAM {
      let message = unsafe { (message as *mut MSG).as_mut() };
      if let Some(message) = message
         && matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN)
         && is_ours(message.wParam, message.lParam & HELD_DOWN != 0)
      {
         message.message = WM_NULL;
      }
   }
   unsafe { CallNextHookEx(ptr::null_mut(), code, removed, message) }
}

fn is_ours(key: WPARAM, held: bool) -> bool {
   if key == WPARAM::from(VK_F1) && keys::is_f1_ours() {
      return true;
   }
   let letter = u8::try_from(key).ok().filter(u8::is_ascii_alphanumeric);
   let Some(key) = letter.filter(|_| !held && !is_alt_gr_pressed()) else {
      return false;
   };
   let shortcut = Shortcut {
      key,
      ctrl: down(VK_CONTROL),
      shift: down(VK_SHIFT),
      alt: down(VK_MENU),
   };
   let devtools = Shortcut {
      key:   VK_X as u8,
      ctrl:  true,
      shift: true,
      alt:   false,
   };
   if shortcut == devtools {
      tray::bring_up_devtools();
      return true;
   }
   keys::taken_by_plugin(shortcut)
}
