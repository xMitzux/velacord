use std::{
   ffi::c_void,
   io::{
      Read,
      Write,
   },
   ptr,
};

const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const WM_TIMER: u32 = 0x0113;
const WM_CLOSE: u32 = 0x0010;
const MA_NOACTIVATE: isize = 3;
const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const SM_XVIRTUALSCREEN: i32 = 76;
const SM_CXVIRTUALSCREEN: i32 = 78;
const SW_SHOWNA: i32 = 8;
const NULL_PEN: i32 = 8;
const TRANSPARENT: i32 = 1;
const DT_CENTER: u32 = 0x0001;
const DT_WORDBREAK: u32 = 0x0010;
const DT_CALCRECT: u32 = 0x0400;
const DT_NOPREFIX: u32 = 0x0800;
const SRCCOPY: u32 = 0x00CC_0020;
const WIDTH: i32 = 1280;
const HEIGHT: i32 = 720;
const GAP: i32 = 100;
const PADDING: i32 = 64;
const TICK_MS: u32 = 1000;
const STEPS: i32 = 64;
const TIMER_ID: usize = 1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
   left:   i32,
   top:    i32,
   right:  i32,
   bottom: i32,
}

#[repr(C)]
struct Msg {
   hwnd:    isize,
   message: u32,
   wparam:  usize,
   lparam:  isize,
   time:    u32,
   pt:      [i32; 2],
   private: u32,
}

#[repr(C)]
struct WndClass {
   size:       u32,
   style:      u32,
   proc:       unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
   cls_extra:  i32,
   wnd_extra:  i32,
   instance:   isize,
   icon:       isize,
   cursor:     isize,
   background: isize,
   menu_name:  *const u16,
   class_name: *const u16,
   icon_small: isize,
}

#[repr(C)]
struct Paint {
   hdc:        isize,
   erase:      i32,
   rect:       Rect,
   restore:    i32,
   inc_update: i32,
   reserved:   [u8; 32],
}

#[link(name = "user32")]
unsafe extern "system" {
   fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
   fn TranslateMessage(msg: *const Msg) -> i32;
   fn DispatchMessageW(msg: *const Msg) -> isize;
   fn RegisterClassExW(class: *const WndClass) -> u16;
   fn CreateWindowExW(
      ex_style: u32,
      class: *const u16,
      title: *const u16,
      style: u32,
      x: i32,
      y: i32,
      width: i32,
      height: i32,
      parent: isize,
      menu: isize,
      instance: *mut c_void,
      param: *const c_void,
   ) -> isize;
   fn DefWindowProcW(hwnd: isize, message: u32, wparam: usize, lparam: isize) -> isize;
   fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
   fn GetClientRect(hwnd: isize, rect: *mut Rect) -> i32;
   fn SetTimer(hwnd: isize, id: usize, elapsed: u32, proc: *const c_void) -> usize;
   fn InvalidateRect(hwnd: isize, rect: *const c_void, erase: i32) -> i32;
   fn BeginPaint(hwnd: isize, paint: *mut Paint) -> isize;
   fn EndPaint(hwnd: isize, paint: *const Paint) -> i32;
   fn FillRect(hdc: isize, rect: *const Rect, brush: isize) -> i32;
   fn DrawTextW(hdc: isize, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
   fn GetSystemMetrics(index: i32) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
   fn CreateSolidBrush(color: u32) -> isize;
   fn DeleteObject(object: isize) -> i32;
   fn SelectObject(hdc: isize, object: isize) -> isize;
   fn GetStockObject(which: i32) -> isize;
   fn Ellipse(hdc: isize, left: i32, top: i32, right: i32, bottom: i32) -> i32;
   fn SetBkMode(hdc: isize, mode: i32) -> i32;
   fn SetTextColor(hdc: isize, color: u32) -> u32;
   fn CreateFontW(
      height: i32,
      width: i32,
      escapement: i32,
      orientation: i32,
      weight: i32,
      italic: u32,
      underline: u32,
      strike: u32,
      charset: u32,
      precision: u32,
      clip: u32,
      quality: u32,
      pitch: u32,
      face: *const u16,
   ) -> isize;
   fn CreateCompatibleDC(hdc: isize) -> isize;
   fn CreateCompatibleBitmap(hdc: isize, width: i32, height: i32) -> isize;
   fn BitBlt(
      dst: isize,
      x: i32,
      y: i32,
      cx: i32,
      cy: i32,
      src: isize,
      sx: i32,
      sy: i32,
      rop: u32,
   ) -> i32;
   fn DeleteDC(hdc: isize) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
   fn GetModuleHandleW(name: *const u16) -> *mut c_void;
}

static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

struct Gdi(isize);

impl Drop for Gdi {
   fn drop(&mut self) {
      if self.0 != 0 {
         unsafe { DeleteObject(self.0) };
      }
   }
}

fn wide(text: &str) -> Vec<u16> {
   text.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
   (blue as u32) << 16 | (green as u32) << 8 | red as u32
}

fn blend(inner: (u8, u8, u8), outer: (u8, u8, u8), at: i32, steps: i32) -> u32 {
   let mix = |from: u8, to: u8| -> u8 {
      let (start, end) = (i32::from(from), i32::from(to));
      u8::try_from(start + (end - start) * at / steps.max(1)).unwrap_or(to)
   };
   rgb(
      mix(inner.0, outer.0),
      mix(inner.1, outer.1),
      mix(inner.2, outer.2),
   )
}

fn text_size(text: &str) -> i32 {
   match text.encode_utf16().count() {
      count if count > 80 => 44,
      count if count > 30 => 60,
      _ => 84,
   }
}

fn text_at(hdc: isize, text: &str, rect: &mut Rect, format: u32) {
   let wide = text.encode_utf16().collect::<Vec<_>>();
   let count = i32::try_from(wide.len()).unwrap_or(i32::MAX);
   unsafe { DrawTextW(hdc, wide.as_ptr(), count, rect, format | DT_NOPREFIX) };
}

#[expect(
   clippy::cast_possible_truncation,
   reason = "pixel math on a fixed window size"
)]
fn paint_into(hdc: isize, size: Rect, text: &str) {
   let width = size.right - size.left;
   let height = size.bottom - size.top;
   let inner = (0x2B, 0x2D, 0x31);
   let outer = (0x0B, 0x0C, 0x0E);
   let base = Gdi(unsafe { CreateSolidBrush(rgb(outer.0, outer.1, outer.2)) });
   unsafe {
      FillRect(hdc, &raw const size, base.0);
      SetBkMode(hdc, TRANSPARENT);
   }
   let (center_x, center_y) = (width / 2, height * 2 / 5);
   let far_x = f64::from(center_x.max(width - center_x));
   let far_y = f64::from(center_y.max(height - center_y));
   let reach = far_x.hypot(far_y);
   unsafe {
      let pen = SelectObject(hdc, GetStockObject(NULL_PEN));
      for step in 0..STEPS {
         let radius = (reach * f64::from(STEPS - step) / f64::from(STEPS)).round() as i32;
         let fill = Gdi(CreateSolidBrush(blend(inner, outer, STEPS - step, STEPS)));
         let brush = SelectObject(hdc, fill.0);
         Ellipse(
            hdc,
            center_x - radius,
            center_y - radius,
            center_x + radius,
            center_y + radius,
         );
         SelectObject(hdc, brush);
      }
      SelectObject(hdc, pen);
   }
   let shown = if text.is_empty() { " " } else { text };
   let face_name = wide("Segoe UI");
   let face = Gdi(unsafe {
      CreateFontW(
         -text_size(shown),
         0,
         0,
         0,
         700,
         0,
         0,
         0,
         1,
         0,
         0,
         5,
         0,
         face_name.as_ptr(),
      )
   });
   let previous = unsafe { SelectObject(hdc, face.0) };
   unsafe { SetTextColor(hdc, rgb(0xF2, 0xF3, 0xF5)) };
   let format = DT_CENTER | DT_WORDBREAK;
   let mut measure = Rect {
      left:   PADDING,
      top:    0,
      right:  width - PADDING,
      bottom: 0,
   };
   text_at(hdc, shown, &mut measure, format | DT_CALCRECT);
   let tall = (measure.bottom - measure.top).min(height);
   let mut place = Rect {
      left:   PADDING,
      top:    (height - tall) / 2,
      right:  width - PADDING,
      bottom: (height - tall) / 2 + tall,
   };
   text_at(hdc, shown, &mut place, format);
   unsafe { SelectObject(hdc, previous) };
}

fn paint(hwnd: isize) {
   let mut paint = Paint {
      hdc:        0,
      erase:      0,
      rect:       Rect::default(),
      restore:    0,
      inc_update: 0,
      reserved:   [0; 32],
   };
   let hdc = unsafe { BeginPaint(hwnd, &raw mut paint) };
   if hdc == 0 {
      return;
   }
   let mut size = Rect::default();
   unsafe { GetClientRect(hwnd, &raw mut size) };
   if size.right > 0 && size.bottom > 0 {
      unsafe {
         let memory = CreateCompatibleDC(hdc);
         let bitmap = CreateCompatibleBitmap(hdc, size.right, size.bottom);
         if memory != 0 && bitmap != 0 {
            let old = SelectObject(memory, bitmap);
            paint_into(memory, size, TEXT.get().map_or("", String::as_str));
            BitBlt(hdc, 0, 0, size.right, size.bottom, memory, 0, 0, SRCCOPY);
            SelectObject(memory, old);
         }
         if bitmap != 0 {
            DeleteObject(bitmap);
         }
         if memory != 0 {
            DeleteDC(memory);
         }
      }
   }
   unsafe { EndPaint(hwnd, &raw const paint) };
}

unsafe extern "system" fn card_proc(
   hwnd: isize,
   message: u32,
   wparam: usize,
   lparam: isize,
) -> isize {
   match message {
      WM_PAINT => {
         paint(hwnd);
         0
      },
      WM_ERASEBKGND => 1,
      WM_MOUSEACTIVATE => MA_NOACTIVATE,
      WM_TIMER if wparam == TIMER_ID => {
         unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
         0
      },
      WM_CLOSE => 0,
      _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
   }
}

fn open() -> Option<isize> {
   let name = wide("VelacordStreamCard");
   let instance = unsafe { GetModuleHandleW(ptr::null()) };
   let class = WndClass {
      size:       u32::try_from(size_of::<WndClass>()).unwrap_or(0),
      style:      0,
      proc:       card_proc,
      cls_extra:  0,
      wnd_extra:  0,
      instance:   instance.addr().cast_signed(),
      icon:       0,
      cursor:     0,
      background: 0,
      menu_name:  ptr::null(),
      class_name: name.as_ptr(),
      icon_small: 0,
   };
   if unsafe { RegisterClassExW(&raw const class) } == 0 {
      return None;
   }
   let left =
      unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) } + GAP;
   let title = wide("FakeLive");
   let hwnd = unsafe {
      CreateWindowExW(
         WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
         name.as_ptr(),
         title.as_ptr(),
         WS_POPUP,
         left,
         0,
         WIDTH,
         HEIGHT,
         0,
         0,
         instance,
         ptr::null(),
      )
   };
   if hwnd == 0 {
      return None;
   }
   unsafe {
      SetTimer(hwnd, TIMER_ID, TICK_MS, ptr::null());
      ShowWindow(hwnd, SW_SHOWNA);
   }
   Some(hwnd)
}

pub fn run(text: &str) -> ! {
   let _ = TEXT.set(text.to_owned());
   let Some(hwnd) = open() else {
      std::process::exit(1);
   };
   let mut out = std::io::stdout();
   if writeln!(out, "{}", hwnd.cast_unsigned())
      .and_then(|()| out.flush())
      .is_err()
   {
      std::process::exit(1);
   }
   std::thread::spawn(|| {
      let mut sink = [0u8; 64];
      let mut input = std::io::stdin();
      while matches!(input.read(&mut sink), Ok(read) if read > 0) {}
      std::process::exit(0);
   });
   let mut msg = Msg {
      hwnd:    0,
      message: 0,
      wparam:  0,
      lparam:  0,
      time:    0,
      pt:      [0; 2],
      private: 0,
   };
   while unsafe { GetMessageW(&raw mut msg, 0, 0, 0) } > 0 {
      unsafe {
         TranslateMessage(&raw const msg);
         DispatchMessageW(&raw const msg);
      }
   }
   std::process::exit(0);
}
