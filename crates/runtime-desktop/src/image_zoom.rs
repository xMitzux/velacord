use std::{
   ffi::c_void,
   ptr,
   sync::{
      Mutex,
      OnceLock,
      atomic::{
         AtomicBool,
         AtomicIsize,
         AtomicU64,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::ZoomLens;
use phoenix_sigs::locate::media_viewer::{
   ImageViewer,
   image_viewer,
};

use crate::{
   detour::{
      Original,
      guarded,
   },
   gpui::{
      self,
      BareBox,
      ClosureTable,
      RawElement,
      argb_as_hsla,
      gpui_px,
   },
   located::{
      self,
      LazyMap,
      OrWarn,
   },
   modal,
   os,
   switches::locked,
};

type ViewCall =
   unsafe extern "C" fn(*mut u8, *mut u8, *const f32, usize, usize, usize, usize, usize) -> *mut u8;

const ITEM_URL: usize = 64;
const CLIPS_OVERFLOW: u8 = 2;
const BORDER_PX: f32 = 2.0;
const BORDER_COLOR: u32 = 0xFF80_8080;
const HOLD_AFTER: Duration = Duration::from_millis(180);
const HOLD_MOVED: f32 = 5.0;
const LOST_AFTER: Duration = Duration::from_millis(400);
const MIN_ZOOM: f32 = 1.0;
const MAX_ZOOM: f32 = 50.0;
const MIN_SIZE: f32 = 50.0;
const MAX_SIZE: f32 = 1000.0;

#[derive(Clone)]
struct View {
   rect:  [f32; 4],
   url:   String,
   frame: u64,
}

#[derive(Clone, Copy)]
struct Press {
   at:       Instant,
   point:    (f32, f32),
   released: Option<Instant>,
}

static VIEWED: Original<ViewCall> = Original::new();
static FIELDS: OnceLock<ImageViewer> = OnceLock::new();
static PRESS: Mutex<Option<Press>> = Mutex::new(None);
static LENS: Mutex<Option<ZoomLens>> = Mutex::new(None);
static VIEW: Mutex<Option<View>> = Mutex::new(None);
static FRAME: AtomicU64 = AtomicU64::new(0);
static HOLDING: AtomicBool = AtomicBool::new(false);
static HOOK: AtomicIsize = AtomicIsize::new(0);
static WINDOW_PTR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static APP_PTR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
const VIEWER: crate::redraw::Target = crate::redraw::Target::View(usize::MAX - 0x200);

static PRESS_TABLE: ClosureTable = ClosureTable::zst(press as *const c_void);

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("media_viewer::image_viewer", || image_viewer(ix));
   let Some(found) = found.or_warn("image zoom", "") else {
      return;
   };
   let ImageViewer {
      view, index, zoom, ..
   } = found;
   FIELDS.get_or_init(|| found);
   if unsafe { VIEWED.at_entry(image, view, draw_view, "image zoom: hook failed") } {
      log::info!("image zoom: hooked @ {view:#x}, index +{index:#x}, zoom +{zoom:#x}");
   }
}

pub fn set_lens(lens: Option<ZoomLens>) -> bool {
   if !VIEWED.is_hooked() {
      return false;
   }
   let lens = lens.map(|lens| {
      ZoomLens {
         zoom: lens.zoom.clamp(MIN_ZOOM, MAX_ZOOM),
         size: lens.size.clamp(MIN_SIZE, MAX_SIZE),
         ..lens
      }
   });
   *locked(&LENS) = lens;
   if lens.is_none() {
      release_hold();
   }
   crate::redraw::redraw_somehow(&[VIEWER]);
   true
}

pub fn lens() -> Option<ZoomLens> {
   *locked(&LENS)
}

unsafe fn read<T: Copy>(base: usize, offset: usize) -> T {
   unsafe { ((base + offset) as *const T).read_unaligned() }
}

unsafe fn shown_url(viewer: usize, fields: &ImageViewer) -> Option<String> {
   let index: usize = unsafe { read(viewer, fields.index) };
   let count: usize = unsafe { read(viewer, fields.count) };
   let items: usize = unsafe { read(viewer, fields.items) };
   if items == 0 || index >= count || count > 10_000 {
      return None;
   }
   let field = items + index * fields.stride + ITEM_URL;
   let ptr: usize = unsafe { read(field, 8) };
   let len: usize = unsafe { read(field, 16) };
   if ptr == 0 || !(8..8192).contains(&len) {
      return None;
   }
   let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
   let url = std::str::from_utf8(bytes).ok()?;
   url.starts_with("https://").then(|| url.to_owned())
}

unsafe extern "C" fn draw_view(
   out: *mut u8,
   viewer: *mut u8,
   rect: *const f32,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   a8: usize,
) -> *mut u8 {
   let result = unsafe { VIEWED.function()(out, viewer, rect, a4, a5, a6, a7, a8) };
   if viewer.is_null() || rect.is_null() || out.is_null() {
      return result;
   }
   let (Some(lens), Some(fields)) = (lens(), FIELDS.get()) else {
      return result;
   };
   let window = WINDOW_PTR.load(Ordering::Acquire);
   if window != 0 {
      unsafe { crate::redraw::capture(VIEWER, ptr::with_exposed_provenance_mut(window)) };
   }
   let _ = std::panic::catch_unwind(|| unsafe {
      let base = viewer as usize;
      let zoomed = read::<f32>(base, fields.zoom) > 1.001;
      let bounds = std::slice::from_raw_parts(rect, 4);
      let view =
         (!zoomed && bounds.iter().all(|v| v.is_finite()) && bounds[2] > 1.0 && bounds[3] > 1.0)
            .then(|| shown_url(base, fields))
            .flatten()
            .map(|url| {
               View {
                  rect: [bounds[0], bounds[1], bounds[2], bounds[3]],
                  url,
                  frame: FRAME.load(Ordering::Acquire),
               }
            });
      *locked(&VIEW) = view.clone();
      if let Some(view) = view {
         let app = APP_PTR.load(Ordering::Acquire);
         gpui::inside_app(ptr::with_exposed_provenance_mut(app), || {
            wrap(out.cast(), &view, lens)
         });
      }
   });
   result
}

fn wrap(out: *mut RawElement, view: &View, lens: ZoomLens) {
   let Some(mut root) = gpui::covering() else {
      return;
   };
   let mut image = unsafe { ptr::read(out) };
   if !gpui::append_any(&mut root, &mut image) {
      return;
   }
   let [left, top, width, height] = view.rect;
   if let Some(mut catcher) = gpui::placed(view.rect) {
      modal::on_mouse_press(&mut catcher, ptr::dangling_mut::<u8>(), &PRESS_TABLE);
      root = gpui::append_box(root, catcher);
   }
   if HOLDING.load(Ordering::Acquire)
      && let Some(point) = cursor()
      && point.0 >= left
      && point.0 <= left + width
      && point.1 >= top
      && point.1 <= top + height
      && let Some(div) = lens_div(view, lens, point)
   {
      root = gpui::append_box(root, div);
   }
   gpui::store_any(root, out);
}

#[cfg(windows)]
mod win {
   #[repr(C)]
   pub struct Point {
      pub x: i32,
      pub y: i32,
   }

   #[repr(C)]
   pub struct MouseHook {
      pub pt:         Point,
      pub hwnd:       isize,
      pub hit:        u32,
      pub extra:      usize,
      pub mouse_data: u32,
   }

   #[link(name = "user32")]
   unsafe extern "system" {
      pub fn GetCursorPos(point: *mut Point) -> i32;
      pub fn ScreenToClient(hwnd: isize, point: *mut Point) -> i32;
      pub fn GetActiveWindow() -> isize;
      pub fn GetDpiForWindow(hwnd: isize) -> u32;
      pub fn SetWindowsHookExW(
         id: i32,
         hook: unsafe extern "system" fn(i32, usize, isize) -> isize,
         module: isize,
         thread: u32,
      ) -> isize;
      pub fn UnhookWindowsHookEx(hook: isize) -> i32;
      pub fn CallNextHookEx(hook: isize, code: i32, wparam: usize, lparam: isize) -> isize;
      pub fn GetKeyState(key: i32) -> i16;
      pub fn PostMessageW(hwnd: isize, message: u32, wparam: usize, lparam: isize) -> i32;
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      pub fn GetCurrentThreadId() -> u32;
   }
}

#[cfg(windows)]
static WINDOW: AtomicIsize = AtomicIsize::new(0);

#[cfg(windows)]
fn cursor() -> Option<(f32, f32)> {
   let hwnd = WINDOW.load(Ordering::Acquire);
   if hwnd == 0 {
      return None;
   }
   let mut point = win::Point { x: 0, y: 0 };
   unsafe {
      if win::GetCursorPos(&raw mut point) == 0 || win::ScreenToClient(hwnd, &raw mut point) == 0 {
         return None;
      }
   }
   let dpi = unsafe { win::GetDpiForWindow(hwnd) };
   #[expect(clippy::cast_precision_loss, reason = "screen coordinates")]
   let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
   #[expect(clippy::cast_precision_loss, reason = "screen coordinates")]
   Some((point.x as f32 / scale, point.y as f32 / scale))
}

#[cfg(not(windows))]
const fn cursor() -> Option<(f32, f32)> {
   None
}

#[cfg(windows)]
unsafe extern "system" fn wheel_hook(code: i32, wparam: usize, lparam: isize) -> isize {
   const WM_LBUTTONUP: u32 = 0x0202;
   const WM_MOUSEWHEEL: usize = 0x020A;
   const OUTSIDE: isize = 0xFFF0_FFF0;
   const MOUSEHOOKSTRUCTEX_DATA: usize = std::mem::offset_of!(win::MouseHook, mouse_data);
   let hook = HOOK.load(Ordering::Acquire);
   if code >= 0 && wparam == WM_MOUSEWHEEL && HOLDING.load(Ordering::Acquire) && lparam != 0 {
      let data =
         unsafe { ((lparam as usize + MOUSEHOOKSTRUCTEX_DATA) as *const u32).read_unaligned() };
      #[expect(
         clippy::cast_possible_truncation,
         reason = "the high word is the signed wheel delta"
      )]
      let delta = f32::from((data >> 16) as u16 as i16);
      let shift = unsafe { win::GetKeyState(0x10) } < 0;
      wheel(delta, shift);
      return 1;
   }
   if code >= 0 && wparam == WM_LBUTTONUP as usize && lparam != 0 {
      let held = HOLDING.load(Ordering::Acquire);
      let next = if held {
         1
      } else {
         unsafe { win::CallNextHookEx(hook, code, wparam, lparam) }
      };
      if code == 0 {
         release_hold();
         let hwnd = unsafe { (*(lparam as *const win::MouseHook)).hwnd };
         if held && unsafe { win::PostMessageW(hwnd, WM_LBUTTONUP, 0, OUTSIDE) } == 0 {
            log::warn!("image zoom: the release was lost");
         }
      }
      return next;
   }
   unsafe { win::CallNextHookEx(hook, code, wparam, lparam) }
}

#[cfg(windows)]
fn wheel(delta: f32, shift: bool) {
   let mut lens = locked(&LENS);
   let Some(lens) = lens.as_mut() else {
      return;
   };
   let sign = if lens.invert { -1.0 } else { 1.0 };
   let delta_y = -delta / 120.0 * 100.0 * sign;
   if shift {
      lens.size = (lens.size + delta_y * lens.speed).clamp(MIN_SIZE, MAX_SIZE);
   } else {
      lens.zoom = (lens.zoom + delta_y / 100.0 * lens.speed).clamp(MIN_ZOOM, MAX_ZOOM);
   }
}

#[cfg(windows)]
fn hook_wheel() {
   const WH_MOUSE: i32 = 7;
   if HOOK.load(Ordering::Acquire) != 0 {
      return;
   }
   let hook = unsafe { win::SetWindowsHookExW(WH_MOUSE, wheel_hook, 0, win::GetCurrentThreadId()) };
   HOOK.store(hook, Ordering::Release);
}

#[cfg(not(windows))]
const fn hook_wheel() {}

fn unhook_wheel() {
   let hook = HOOK.swap(0, Ordering::AcqRel);
   #[cfg(windows)]
   if hook != 0 {
      unsafe { win::UnhookWindowsHookEx(hook) };
   }
   #[cfg(not(windows))]
   let _ = hook;
}

unsafe fn press(
   _data: *const u8,
   event: *mut u8,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   guarded(|| {
      let is_left = phase == modal::BUBBLING
         && modal::hovered(hit_area, window)
         && unsafe { modal::is_left(event) };
      if !is_left || lens().is_none() {
         return;
      }
      #[cfg(windows)]
      WINDOW.store(unsafe { win::GetActiveWindow() }, Ordering::Release);
      if let Some(point) = cursor() {
         *locked(&PRESS) = Some(Press {
            at: Instant::now(),
            point,
            released: None,
         });
         hook_wheel();
         crate::redraw::redraw_somehow(&[VIEWER]);
      }
   });
}

fn lens_div(view: &View, lens: ZoomLens, (x, y): (f32, f32)) -> Option<BareBox> {
   let size = lens.size;
   let mut div = gpui::placed([
      x - size / 2.0 - BORDER_PX,
      y - size / 2.0 - BORDER_PX,
      size + BORDER_PX * 2.0,
      size + BORDER_PX * 2.0,
   ])?;
   let radius = if lens.square {
      0.0
   } else {
      size / 2.0 + BORDER_PX
   };
   gpui::dress_box(&mut div, |s| {
      s.set(s.at.overflow.x, CLIPS_OVERFLOW);
      s.set(s.at.overflow.y, CLIPS_OVERFLOW);
      s.lengths(&s.at.border.widths, gpui_px(BORDER_PX));
      s.hsla(s.at.border.color, argb_as_hsla(BORDER_COLOR));
      s.lengths(&s.at.border.corners, gpui_px(radius));
   });
   let [left, top, width, height] = view.rect;
   let image_x = -((x - left) * lens.zoom - size / 2.0);
   let image_y = -((y - top) * lens.zoom - size / 2.0);
   let mut image = gpui::image_placed(
      &view.url,
      image_x,
      image_y,
      width * lens.zoom,
      height * lens.zoom,
   )?;
   gpui::append_any(&mut div, &mut image);
   Some(div)
}

pub fn overlay(window: *mut c_void, app: *mut c_void) -> Option<BareBox> {
   let frame = FRAME.fetch_add(1, Ordering::AcqRel) + 1;
   WINDOW_PTR.store(window.expose_provenance(), Ordering::Release);
   if !app.is_null() {
      APP_PTR.store(app.expose_provenance(), Ordering::Release);
   }
   let mut press = (*locked(&PRESS))?;
   let seen = locked(&VIEW).as_ref().map(|view| view.frame);
   if os::is_primary_down() == Some(false) {
      press.released.get_or_insert_with(Instant::now);
   }
   let lost = press.released.is_some_and(|at| at.elapsed() > LOST_AFTER);
   if lost || lens().is_none() || seen.is_none_or(|seen| seen + 3 < frame) {
      release_hold();
   } else {
      *locked(&PRESS) = Some(press);
      if press.released.is_none() && (press.at.elapsed() >= HOLD_AFTER || strayed(press.point)) {
         HOLDING.store(true, Ordering::Release);
      }
   }
   crate::redraw::redraw_somehow(&[VIEWER]);
   unsafe { modal::request_animation_frame(window, app) };
   None
}

fn strayed((x, y): (f32, f32)) -> bool {
   cursor().is_some_and(|now| (now.0 - x).hypot(now.1 - y) > HOLD_MOVED)
}

fn release_hold() {
   *locked(&PRESS) = None;
   HOLDING.store(false, Ordering::Release);
   unhook_wheel();
   crate::redraw::redraw_somehow(&[VIEWER]);
}
