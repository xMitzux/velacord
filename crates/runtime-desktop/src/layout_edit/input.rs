use super::rules::Point;

#[cfg(windows)]
mod windows {
   use std::sync::atomic::{
      AtomicIsize,
      Ordering,
   };

   use super::Point;
   use crate::layout_edit::{
      self,
      Key,
   };

   #[repr(C)]
   #[derive(Clone, Copy, Default)]
   struct Spot {
      x: i32,
      y: i32,
   }

   #[repr(C)]
   #[derive(Clone, Copy, Default)]
   struct Area {
      left:   i32,
      top:    i32,
      right:  i32,
      bottom: i32,
   }

   #[repr(C)]
   struct Message {
      hwnd:    isize,
      message: u32,
      wparam:  usize,
      lparam:  isize,
      time:    u32,
      point:   Spot,
   }

   type Hook = unsafe extern "system" fn(i32, usize, isize) -> isize;
   type Each = unsafe extern "system" fn(isize, isize) -> i32;

   #[link(name = "user32")]
   unsafe extern "system" {
      fn SetWindowsHookExW(id: i32, hook: Hook, module: isize, thread: u32) -> isize;
      fn UnhookWindowsHookEx(hook: isize) -> i32;
      fn CallNextHookEx(hook: isize, code: i32, wparam: usize, lparam: isize) -> isize;
      fn EnumThreadWindows(thread: u32, each: Each, lparam: isize) -> i32;
      fn GetClassNameW(hwnd: isize, buf: *mut u16, most: i32) -> i32;
      fn IsWindowVisible(hwnd: isize) -> i32;
      fn GetClientRect(hwnd: isize, area: *mut Area) -> i32;
      fn ScreenToClient(hwnd: isize, point: *mut Spot) -> i32;
      fn GetDpiForWindow(hwnd: isize) -> u32;
      fn GetKeyState(key: i32) -> i16;
      fn SetCapture(hwnd: isize) -> isize;
      fn ReleaseCapture() -> i32;
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetCurrentThreadId() -> u32;
   }

   const GET_MESSAGE: i32 = 3;
   const REMOVED: usize = 1;
   const CAPTION: usize = 2;
   const WM_NULL: u32 = 0;
   const MOVE: u32 = 0x0200;
   const DOWN: u32 = 0x0201;
   const UP: u32 = 0x0202;
   const DOUBLE: u32 = 0x0203;
   const LAST_MOUSE: u32 = 0x020E;
   const FRAME_MOVE: u32 = 0x00A0;
   const FRAME_DOWN: u32 = 0x00A1;
   const FRAME_DOUBLE: u32 = 0x00A3;
   const FRAME_LAST: u32 = 0x00A9;
   const KEY_PRESSED: u32 = 0x0100;
   const SYSTEM_KEY_DOWN: u32 = 0x0104;
   const LAST_KEY: u32 = 0x0109;
   const F4: usize = 0x73;

   static HOOK: AtomicIsize = AtomicIsize::new(0);
   static WINDOW: AtomicIsize = AtomicIsize::new(0);

   unsafe extern "system" fn biggest(hwnd: isize, found: isize) -> i32 {
      let found = unsafe { &mut *(found as *mut (isize, i64)) };
      let mut class = [0u16; 32];
      let mut area = Area::default();
      let named = unsafe {
         if IsWindowVisible(hwnd) == 0 || GetClientRect(hwnd, &raw mut area) == 0 {
            return 1;
         }
         GetClassNameW(hwnd, class.as_mut_ptr(), 32)
      };
      let class = usize::try_from(named).ok().and_then(|len| class.get(..len));
      if class.is_some_and(|class| String::from_utf16_lossy(class) == "Zed::Window") {
         let size = i64::from(area.right) * i64::from(area.bottom);
         if size > found.1 {
            *found = (hwnd, size);
         }
      }
      1
   }

   pub fn start() -> bool {
      if HOOK.load(Ordering::Acquire) != 0 {
         return true;
      }
      let mut found = (0isize, 0i64);
      unsafe {
         EnumThreadWindows(
            GetCurrentThreadId(),
            biggest,
            (&raw mut found).addr().cast_signed(),
         );
      }
      if found.0 == 0 {
         return false;
      }
      WINDOW.store(found.0, Ordering::Release);
      let hook = unsafe { SetWindowsHookExW(GET_MESSAGE, read, 0, GetCurrentThreadId()) };
      HOOK.store(hook, Ordering::Release);
      hook != 0
   }

   pub fn stop() {
      let hook = HOOK.swap(0, Ordering::AcqRel);
      if hook != 0 && unsafe { UnhookWindowsHookEx(hook) } == 0 {
         log::warn!("layout editor: the mouse hook did not let go");
      }
   }

   fn scale(hwnd: isize) -> f32 {
      match u16::try_from(unsafe { GetDpiForWindow(hwnd) }) {
         Ok(dpi) if dpi > 0 => f32::from(dpi) / 96.0,
         _ => 1.0,
      }
   }

   #[expect(
      clippy::cast_precision_loss,
      reason = "screen sizes stay far below 2^24"
   )]
   pub fn size_of_window() -> Option<[f32; 2]> {
      let hwnd = WINDOW.load(Ordering::Acquire);
      let mut area = Area::default();
      if hwnd == 0 || unsafe { GetClientRect(hwnd, &raw mut area) } == 0 {
         return None;
      }
      let scale = scale(hwnd);
      Some([area.right as f32 / scale, area.bottom as f32 / scale])
   }

   #[expect(
      clippy::cast_possible_truncation,
      reason = "both coordinates are 16 bit words"
   )]
   const fn packed(lparam: isize) -> Spot {
      Spot {
         x: (lparam & 0xFFFF) as u16 as i16 as i32,
         y: ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32,
      }
   }

   #[expect(
      clippy::cast_precision_loss,
      reason = "screen coordinates stay far below 2^24"
   )]
   fn point(hwnd: isize, lparam: isize, screen: bool) -> Point {
      let mut spot = packed(lparam);
      if screen {
         unsafe { ScreenToClient(hwnd, &raw mut spot) };
      }
      let scale = scale(hwnd);
      [spot.x as f32 / scale, spot.y as f32 / scale]
   }

   fn pressed(key: i32) -> bool {
      unsafe { GetKeyState(key) < 0 }
   }

   fn taken(message: &Message) -> bool {
      const ALT: i32 = 0x12;
      let Message {
         hwnd,
         message,
         wparam,
         lparam,
         ..
      } = *message;
      match message {
         MOVE => {
            layout_edit::pointer_moved(point(hwnd, lparam, false), wparam & 1 != 0, pressed(ALT))
         },
         DOWN | DOUBLE => {
            unsafe { SetCapture(hwnd) };
            layout_edit::pointer_down(point(hwnd, lparam, false));
            true
         },
         UP => {
            unsafe { ReleaseCapture() };
            layout_edit::pointer_up();
            true
         },
         MOVE..=LAST_MOUSE => true,
         FRAME_MOVE..=FRAME_LAST if wparam == CAPTION => {
            let point = point(hwnd, lparam, true);
            match message {
               FRAME_MOVE => {
                  layout_edit::pointer_moved(point, false, pressed(ALT));
               },
               FRAME_DOWN | FRAME_DOUBLE => {
                  unsafe { SetCapture(hwnd) };
                  layout_edit::pointer_down(point);
               },
               _ => {},
            }
            true
         },
         SYSTEM_KEY_DOWN if wparam == F4 => false,
         KEY_PRESSED | SYSTEM_KEY_DOWN => {
            key(wparam);
            true
         },
         KEY_PRESSED..=LAST_KEY => true,
         _ => false,
      }
   }

   fn key(code: usize) {
      const SHIFT: i32 = 0x10;
      const CONTROL: i32 = 0x11;
      let control = pressed(CONTROL);
      let key = match code {
         0x1B => Key::Escape,
         0x09 => Key::Next(pressed(SHIFT)),
         0x25 => Key::Arrow([-1.0, 0.0]),
         0x26 => Key::Arrow([0.0, -1.0]),
         0x27 => Key::Arrow([1.0, 0.0]),
         0x28 => Key::Arrow([0.0, 1.0]),
         0x5A if control && pressed(SHIFT) => Key::Redo,
         0x5A if control => Key::Undo,
         0x59 if control => Key::Redo,
         _ => return,
      };
      layout_edit::key(key, pressed(SHIFT), control);
   }

   unsafe extern "system" fn read(code: i32, removed: usize, lparam: isize) -> isize {
      if code >= 0 && removed == REMOVED && lparam != 0 {
         let message = unsafe { &mut *(lparam as *mut Message) };
         if message.hwnd == WINDOW.load(Ordering::Acquire) && layout_edit::is_open() {
            let taken = std::panic::catch_unwind(|| taken(message)).unwrap_or(false);
            if taken {
               message.message = WM_NULL;
            }
         }
      }
      unsafe { CallNextHookEx(0, code, removed, lparam) }
   }
}

#[cfg(windows)]
pub use windows::{
   size_of_window,
   start,
   stop,
};

#[cfg(not(windows))]
pub const fn start() -> bool {
   false
}

#[cfg(not(windows))]
pub const fn stop() {}

#[cfg(not(windows))]
pub const fn size_of_window() -> Option<Point> {
   None
}
