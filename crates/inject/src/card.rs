use std::{
   array,
   io::{
      self,
      Read as _,
      Write as _,
   },
   process::exit,
   ptr,
   sync::OnceLock,
   thread,
};

use windows_sys::Win32::{
   Foundation::{
      COLORREF,
      HWND,
      LPARAM,
      LRESULT,
      RECT,
      WPARAM,
   },
   Graphics::Gdi::{
      BeginPaint,
      BitBlt,
      CLEARTYPE_QUALITY,
      CreateCompatibleBitmap,
      CreateCompatibleDC,
      CreateFontW,
      CreateSolidBrush,
      DEFAULT_CHARSET,
      DRAW_TEXT_FORMAT,
      DT_CALCRECT,
      DT_CENTER,
      DT_NOPREFIX,
      DT_WORDBREAK,
      DeleteDC,
      DeleteObject,
      DrawTextW,
      Ellipse,
      EndPaint,
      FW_BOLD,
      FillRect,
      GetStockObject,
      HDC,
      HGDIOBJ,
      InvalidateRect,
      NULL_PEN,
      PAINTSTRUCT,
      SRCCOPY,
      SelectObject,
      SetBkMode,
      SetTextColor,
      TRANSPARENT,
   },
   System::LibraryLoader::GetModuleHandleW,
   UI::WindowsAndMessaging::{
      CreateWindowExW,
      DefWindowProcW,
      DispatchMessageW,
      GetClientRect,
      GetMessageW,
      GetSystemMetrics,
      MA_NOACTIVATE,
      MSG,
      RegisterClassExW,
      SM_CXVIRTUALSCREEN,
      SM_XVIRTUALSCREEN,
      SW_SHOWNA,
      SetTimer,
      ShowWindow,
      TranslateMessage,
      WM_CLOSE,
      WM_ERASEBKGND,
      WM_MOUSEACTIVATE,
      WM_PAINT,
      WM_TIMER,
      WNDCLASSEXW,
      WS_EX_NOACTIVATE,
      WS_EX_TOOLWINDOW,
      WS_POPUP,
   },
};

use crate::process::wide;

const WIDTH: i32 = 1280;
const HEIGHT: i32 = 720;
const GAP: i32 = 100;
const PADDING: i32 = 64;
const RINGS: i32 = 64;
const TICK: usize = 1;
const TICK_MS: u32 = 1000;

const MIDDLE: [u8; 3] = [0x2B, 0x2D, 0x31];
const EDGE: [u8; 3] = [0x0B, 0x0C, 0x0E];
const WORDS: [u8; 3] = [0xF2, 0xF3, 0xF5];

static TEXT: OnceLock<String> = OnceLock::new();

struct Drawn(HGDIOBJ);

impl Drop for Drawn {
   fn drop(&mut self) {
      unsafe { DeleteObject(self.0) };
   }
}

const fn color([red, green, blue]: [u8; 3]) -> COLORREF {
   u32::from_le_bytes([red, green, blue, 0])
}

fn ring_color(ring: i32) -> [u8; 3] {
   array::from_fn(|at| {
      let (from, to) = (i32::from(MIDDLE[at]), i32::from(EDGE[at]));
      u8::try_from(from + (to - from) * ring / RINGS).unwrap_or(EDGE[at])
   })
}

const fn letter_height(letters: usize) -> i32 {
   match letters {
      0..=30 => 84,
      31..=80 => 60,
      _ => 44,
   }
}

#[expect(
   clippy::cast_possible_truncation,
   reason = "pixel math on a fixed window size"
)]
unsafe fn draw_background(hdc: HDC, size: &RECT) {
   let (x, y) = (size.right / 2, size.bottom * 2 / 5);
   let reach = f64::from(x.max(size.right - x)).hypot(f64::from(y.max(size.bottom - y)));
   unsafe {
      let edge = Drawn(CreateSolidBrush(color(EDGE)));
      FillRect(hdc, size, edge.0);
      let pen = SelectObject(hdc, GetStockObject(NULL_PEN));
      for ring in (1..=RINGS).rev() {
         let radius = (reach * f64::from(ring) / f64::from(RINGS)).round() as i32;
         let fill = Drawn(CreateSolidBrush(color(ring_color(ring))));
         let brush = SelectObject(hdc, fill.0);
         Ellipse(hdc, x - radius, y - radius, x + radius, y + radius);
         SelectObject(hdc, brush);
      }
      SelectObject(hdc, pen);
   }
}

unsafe fn draw_words(hdc: HDC, size: &RECT, text: &str) {
   let units = text.encode_utf16().collect::<Vec<_>>();
   let draw = |place: &mut RECT, more: DRAW_TEXT_FORMAT| {
      let how = DT_CENTER | DT_WORDBREAK | DT_NOPREFIX | more;
      let length = i32::try_from(units.len()).unwrap_or(i32::MAX);
      unsafe { DrawTextW(hdc, units.as_ptr(), length, place, how) }
   };
   let lines = |top: i32, bottom: i32| {
      RECT {
         left: PADDING,
         top,
         right: size.right - PADDING,
         bottom,
      }
   };
   unsafe {
      let face = Drawn(CreateFontW(
         -letter_height(units.len()),
         0,
         0,
         0,
         FW_BOLD.cast_signed(),
         0,
         0,
         0,
         DEFAULT_CHARSET.into(),
         0,
         0,
         CLEARTYPE_QUALITY.into(),
         0,
         wide("Segoe UI").as_ptr(),
      ));
      let before = SelectObject(hdc, face.0);
      SetBkMode(hdc, TRANSPARENT.cast_signed());
      SetTextColor(hdc, color(WORDS));
      let mut measured = lines(0, 0);
      draw(&mut measured, DT_CALCRECT);
      let tall = (measured.bottom - measured.top).min(size.bottom);
      let top = (size.bottom - tall) / 2;
      draw(&mut lines(top, top + tall), 0);
      SelectObject(hdc, before);
   }
}

fn paint(window: HWND) {
   let (mut paint, mut size) = (PAINTSTRUCT::default(), RECT::default());
   unsafe {
      let screen = BeginPaint(window, &raw mut paint);
      if screen.is_null() {
         return;
      }
      GetClientRect(window, &raw mut size);
      if size.right > 0 && size.bottom > 0 {
         let memory = CreateCompatibleDC(screen);
         let picture = Drawn(CreateCompatibleBitmap(screen, size.right, size.bottom));
         if !memory.is_null() && !picture.0.is_null() {
            let before = SelectObject(memory, picture.0);
            draw_background(memory, &size);
            let text = TEXT.get().filter(|text| !text.is_empty());
            draw_words(memory, &size, text.map_or(" ", String::as_str));
            BitBlt(screen, 0, 0, size.right, size.bottom, memory, 0, 0, SRCCOPY);
            SelectObject(memory, before);
         }
         DeleteDC(memory);
      }
      EndPaint(window, &raw const paint);
   }
}

unsafe extern "system" fn on_message(
   window: HWND,
   message: u32,
   first: WPARAM,
   second: LPARAM,
) -> LRESULT {
   match message {
      WM_PAINT => paint(window),
      WM_TIMER if first == TICK => {
         unsafe { InvalidateRect(window, ptr::null(), 0) };
      },
      WM_CLOSE => {},
      WM_ERASEBKGND => return 1,
      WM_MOUSEACTIVATE => return MA_NOACTIVATE.cast_signed() as LRESULT,
      _ => return unsafe { DefWindowProcW(window, message, first, second) },
   }
   0
}

fn open() -> Option<HWND> {
   let (name, title) = (wide("VelacordStreamCard"), wide("FakeLive"));
   unsafe {
      let program = GetModuleHandleW(ptr::null());
      let class = WNDCLASSEXW {
         cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or_default(),
         lpfnWndProc: Some(on_message),
         hInstance: program,
         lpszClassName: name.as_ptr(),
         ..WNDCLASSEXW::default()
      };
      if RegisterClassExW(&raw const class) == 0 {
         return None;
      }
      let window = CreateWindowExW(
         WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
         name.as_ptr(),
         title.as_ptr(),
         WS_POPUP,
         GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) + GAP,
         0,
         WIDTH,
         HEIGHT,
         ptr::null_mut(),
         ptr::null_mut(),
         program,
         ptr::null(),
      );
      if window.is_null() {
         return None;
      }
      SetTimer(window, TICK, TICK_MS, None);
      ShowWindow(window, SW_SHOWNA);
      Some(window)
   }
}

fn tell(window: HWND) -> io::Result<()> {
   let mut out = io::stdout();
   writeln!(out, "{}", window.addr())?;
   out.flush()
}

pub fn run(text: &str) -> ! {
   TEXT.get_or_init(|| text.to_owned());
   if open().is_none_or(|window| tell(window).is_err()) {
      exit(1);
   }
   thread::spawn(|| {
      let mut input = io::stdin();
      while matches!(input.read(&mut [0; 64]), Ok(1..)) {}
      exit(0);
   });
   let mut message = MSG::default();
   unsafe {
      while GetMessageW(&raw mut message, ptr::null_mut(), 0, 0) > 0 {
         TranslateMessage(&raw const message);
         DispatchMessageW(&raw const message);
      }
   }
   exit(0);
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_card_is_brightest_in_the_middle_and_long_texts_get_smaller() {
      assert_eq!((ring_color(0), ring_color(RINGS)), (MIDDLE, EDGE));
      assert_eq!(color([1, 2, 3]), 0x03_0201);
      assert_eq!([1, 30, 31, 80, 81].map(letter_height), [84, 84, 60, 60, 44]);
   }
}
