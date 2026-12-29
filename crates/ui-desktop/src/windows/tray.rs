use std::{
   ptr,
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
      atomic::{
         AtomicU32,
         Ordering::Relaxed,
      },
   },
};

use windows_sys::Win32::{
   Foundation::{
      HWND,
      LPARAM,
      LRESULT,
      POINT,
      WPARAM,
   },
   System::LibraryLoader::GetModuleHandleW,
   UI::{
      Shell::{
         NIF_ICON,
         NIF_INFO,
         NIF_MESSAGE,
         NIF_TIP,
         NIIF_USER,
         NIM_ADD,
         NIM_DELETE,
         NIM_MODIFY,
         NIN_BALLOONUSERCLICK,
         NOTIFYICONDATAW,
         Shell_NotifyIconW,
      },
      WindowsAndMessaging::{
         AppendMenuW,
         CopyIcon,
         CreateIcon,
         CreatePopupMenu,
         CreateWindowExW,
         DefWindowProcW,
         DestroyIcon,
         DestroyMenu,
         DispatchMessageW,
         GetCursorPos,
         GetMessageW,
         HICON,
         IDI_APPLICATION,
         KillTimer,
         LoadIconW,
         MF_SEPARATOR,
         MF_STRING,
         MSG,
         PostMessageW,
         PostQuitMessage,
         RegisterClassExW,
         RegisterWindowMessageW,
         SetForegroundWindow,
         SetMenuDefaultItem,
         SetTimer,
         TPM_NONOTIFY,
         TPM_RETURNCMD,
         TPM_RIGHTBUTTON,
         TrackPopupMenu,
         TranslateMessage,
         WM_APP,
         WM_DESTROY,
         WM_LBUTTONDBLCLK,
         WM_LBUTTONUP,
         WM_NULL,
         WM_RBUTTONUP,
         WM_TIMER,
         WNDCLASSEXW,
      },
   },
};

use super::{
   keys,
   last_error,
   wide,
};
use crate::{
   DEVTOOLS_SHORTCUT,
   Error,
   logo,
   tray::{
      self,
      Entry,
      MENU,
   },
};

const CLASS: &str = "VelacordTrayWindow";
const TIP: &str = "Velacord: click to open DevTools";
const ICON_SIDE: u32 = 32;
const ICON_NUMBER: u32 = u32::from_be_bytes(*b"VELA");
const ON_ICON: u32 = WM_APP;
const LOOK_FOR_DISCORD: usize = 1;
const LOOK_EVERY_MS: u32 = 250;
const LOOK_AT_MOST: u32 = 240;
const HELD_AT_MOST: usize = 8;

enum Tray {
   Coming(Vec<(String, String)>),
   There(Icon),
   Gone,
}

#[derive(Clone, Copy)]
struct Icon {
   window: HWND,
   image:  HICON,
}

unsafe impl Send for Icon {}

static TRAY: Mutex<Tray> = Mutex::new(Tray::Coming(Vec::new()));
static TASKBAR_IS_NEW: AtomicU32 = AtomicU32::new(0);
static LOOKS: AtomicU32 = AtomicU32::new(0);

fn tray() -> MutexGuard<'static, Tray> {
   TRAY.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn start() {
   crate::in_background("velacord-tray", || {
      if let Err(err) = run() {
         log::warn!("tray: {err}");
         *tray() = Tray::Gone;
      }
   });
}

pub fn notify(title: &str, body: &str) {
   let icon = match &mut *tray() {
      Tray::Coming(held) => {
         if held.len() < HELD_AT_MOST {
            held.push((title.to_owned(), body.to_owned()));
         }
         return;
      },
      Tray::There(icon) => *icon,
      Tray::Gone => return,
   };
   icon.say(title, body);
}

impl Icon {
   fn tell(self, what: u32, fill: impl FnOnce(&mut NOTIFYICONDATAW)) -> bool {
      let mut data = NOTIFYICONDATAW {
         cbSize: size_of::<NOTIFYICONDATAW>() as u32,
         hWnd: self.window,
         uID: ICON_NUMBER,
         ..NOTIFYICONDATAW::default()
      };
      fill(&mut data);
      unsafe { Shell_NotifyIconW(what, &raw const data) != 0 }
   }

   fn show(self) {
      let shown = self.tell(NIM_ADD, |data| {
         data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
         data.uCallbackMessage = ON_ICON;
         data.hIcon = self.image;
         fit(&mut data.szTip, TIP);
      });
      if !shown {
         log::info!("tray: no taskbar yet, the icon comes as soon as Windows starts one");
         return;
      }
      if let Tray::Coming(held) = std::mem::replace(&mut *tray(), Tray::There(self)) {
         held.iter().for_each(|(title, body)| self.say(title, body));
      }
   }

   fn say(self, title: &str, body: &str) {
      let said = self.tell(NIM_MODIFY, |data| {
         data.uFlags = NIF_INFO;
         data.dwInfoFlags = NIIF_USER;
         data.hBalloonIcon = self.image;
         fit(&mut data.szInfoTitle, title);
         fit(&mut data.szInfo, body);
      });
      if !said {
         log::info!("tray: Windows did not take the notification {title:?}");
      }
   }

   fn remove(self) {
      self.tell(NIM_DELETE, |_| {});
      unsafe { DestroyIcon(self.image) };
   }
}

fn fit(place: &mut [u16], text: &str) {
   let mut left = place.len() - 1;
   let mut at = 0;
   for letter in text.chars() {
      let Some(rest) = left.checked_sub(letter.len_utf16()) else {
         break;
      };
      at += letter.encode_utf16(&mut place[at..]).len();
      left = rest;
   }
   place[at..].fill(0);
}

fn draw() -> HICON {
   const MASK: [u8; (ICON_SIDE * ICON_SIDE / 8) as usize] = [0; _];
   let side = ICON_SIDE.cast_signed();
   let pixels = logo::render(ICON_SIDE);
   unsafe {
      let drawn = CreateIcon(
         ptr::null_mut(),
         side,
         side,
         1,
         32,
         MASK.as_ptr(),
         pixels.as_ptr().cast(),
      );
      if drawn.is_null() {
         CopyIcon(LoadIconW(ptr::null_mut(), IDI_APPLICATION))
      } else {
         drawn
      }
   }
}

fn run() -> Result<(), Error> {
   let taskbar_is_new = wide("TaskbarCreated");
   TASKBAR_IS_NEW.store(
      unsafe { RegisterWindowMessageW(taskbar_is_new.as_ptr()) },
      Relaxed,
   );

   let window = open_window()?;
   if unsafe { SetTimer(window, LOOK_FOR_DISCORD, LOOK_EVERY_MS, None) } == 0 {
      log::warn!("devtools: {}", last_error("SetTimer"));
   }
   let image = draw();
   if image.is_null() {
      log::warn!("tray: {}", last_error("CreateIcon"));
   }
   IMAGE.set(image);
   Icon { window, image }.show();

   let mut message = MSG::default();
   unsafe {
      while GetMessageW(&raw mut message, ptr::null_mut(), 0, 0) > 0 {
         TranslateMessage(&raw const message);
         DispatchMessageW(&raw const message);
      }
   }
   Ok(())
}

thread_local! {
   static IMAGE: std::cell::Cell<HICON> = const { std::cell::Cell::new(ptr::null_mut()) };
}

fn open_window() -> Result<HWND, Error> {
   let (class_name, title) = (wide(CLASS), wide("Velacord"));
   unsafe {
      let program = GetModuleHandleW(ptr::null());
      let class = WNDCLASSEXW {
         cbSize: size_of::<WNDCLASSEXW>() as u32,
         lpfnWndProc: Some(on_message),
         hInstance: program,
         lpszClassName: class_name.as_ptr(),
         ..WNDCLASSEXW::default()
      };
      if RegisterClassExW(&raw const class) == 0 {
         log::info!("tray: {}", last_error("RegisterClassExW"));
      }
      let (no_parent, no_menu) = (ptr::null_mut(), ptr::null_mut());
      let window = CreateWindowExW(
         0,
         class_name.as_ptr(),
         title.as_ptr(),
         0,
         0,
         0,
         0,
         0,
         no_parent,
         no_menu,
         program,
         ptr::null(),
      );
      if window.is_null() {
         Err(last_error("CreateWindowExW"))
      } else {
         Ok(window)
      }
   }
}

unsafe extern "system" fn on_message(
   window: HWND,
   message: u32,
   first: WPARAM,
   second: LPARAM,
) -> LRESULT {
   match message {
      ON_ICON => {
         match second as u32 & 0xFFFF {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK | NIN_BALLOONUSERCLICK => tray::open_devtools(),
            WM_RBUTTONUP => {
               if let Some(at) = ask_menu(window) {
                  tray::choose(at);
               }
            },
            _ => {},
         }
      },
      WM_TIMER if first == LOOK_FOR_DISCORD => look_for_discord(window),
      WM_DESTROY => {
         if let Tray::There(icon) = std::mem::replace(&mut *tray(), Tray::Gone) {
            icon.remove();
         }
         unsafe { PostQuitMessage(0) };
      },
      _ if message != 0 && message == TASKBAR_IS_NEW.load(Relaxed) => {
         let image = IMAGE.get();
         Icon { window, image }.show();
      },
      _ => return unsafe { DefWindowProcW(window, message, first, second) },
   }
   0
}

fn look_for_discord(window: HWND) {
   let looks = LOOKS.fetch_add(1, Relaxed) + 1;
   if keys::listen(window) {
      log::info!("devtools: Ctrl+Shift+X and plugin shortcuts hooked on Discord's window thread");
   } else if looks == LOOK_AT_MOST {
      log::warn!("devtools: Discord's window never appeared, Ctrl+Shift+X stays off");
   } else {
      return;
   }
   unsafe { KillTimer(window, LOOK_FOR_DISCORD) };
}

fn ask_menu(window: HWND) -> Option<usize> {
   unsafe {
      let menu = CreatePopupMenu();
      if menu.is_null() {
         return None;
      }
      for (at, entry) in MENU.iter().enumerate() {
         match entry {
            None => AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null()),
            Some((Entry::DevTools, label)) => {
               let label = wide(format!("{label}\t{DEVTOOLS_SHORTCUT}"));
               AppendMenuW(menu, MF_STRING, at + 1, label.as_ptr())
            },
            Some((_, label)) => AppendMenuW(menu, MF_STRING, at + 1, wide(label).as_ptr()),
         };
      }
      SetMenuDefaultItem(menu, 0, 1);

      let mut mouse = POINT::default();
      GetCursorPos(&raw mut mouse);
      SetForegroundWindow(window);
      let chosen = TrackPopupMenu(
         menu,
         TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
         mouse.x,
         mouse.y,
         0,
         window,
         ptr::null(),
      );
      PostMessageW(window, WM_NULL, 0, 0);
      DestroyMenu(menu);
      usize::try_from(chosen).ok()?.checked_sub(1)
   }
}

#[cfg(test)]
mod tests {
   use windows_sys::Win32::{
      Graphics::Gdi::{
         BITMAPINFO,
         BITMAPINFOHEADER,
         DIB_RGB_COLORS,
         DeleteObject,
         GetDC,
         GetDIBits,
         ReleaseDC,
      },
      UI::WindowsAndMessaging::{
         GetIconInfo,
         ICONINFO,
      },
   };

   use super::*;

   #[test]
   fn long_texts_are_cut_between_letters() {
      let mut place = [7_u16; 6];
      fit(&mut place, "abc");
      assert_eq!(place, [97, 98, 99, 0, 0, 0]);
      fit(&mut place, "abcdefgh");
      assert_eq!(place, [97, 98, 99, 100, 101, 0]);
      fit(&mut place, "abcd\u{1F642}");
      assert_eq!(place, [97, 98, 99, 100, 0, 0]);
      fit(&mut place, "abc\u{1F642}");
      assert_eq!(place, [97, 98, 99, 0xD83D, 0xDE42, 0]);
   }

   #[test]
   fn the_icon_keeps_every_pixel_of_the_logo() {
      let side = ICON_SIDE.cast_signed();
      let image = draw();
      let mut parts = ICONINFO::default();
      let mut pixels = vec![0_u32; (ICON_SIDE * ICON_SIDE) as usize];
      let mut shape = BITMAPINFO {
         bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            biHeight: -side,
            biPlanes: 1,
            biBitCount: 32,
            ..BITMAPINFOHEADER::default()
         },
         ..BITMAPINFO::default()
      };
      unsafe {
         assert_ne!(GetIconInfo(image, &raw mut parts), 0);
         let screen = GetDC(ptr::null_mut());
         let lines = GetDIBits(
            screen,
            parts.hbmColor,
            0,
            ICON_SIDE,
            pixels.as_mut_ptr().cast(),
            &raw mut shape,
            DIB_RGB_COLORS,
         );
         ReleaseDC(ptr::null_mut(), screen);
         DeleteObject(parts.hbmColor);
         DeleteObject(parts.hbmMask);
         DestroyIcon(image);
         assert_eq!(lines, side);
      }
      assert_eq!(pixels, logo::render(ICON_SIDE));
   }
}
