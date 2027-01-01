use std::{
   cell::RefCell,
   panic::{
      self,
      AssertUnwindSafe,
   },
   path::PathBuf,
   ptr,
   rc::Rc,
   sync::{
      Arc,
      OnceLock,
      atomic::Ordering,
      mpsc,
   },
};

use image::RgbImage;
use phoenix_runtime::{
   LockFace,
   LockMood,
};
use windows_sys::Win32::{
   Foundation::{
      HWND,
      LPARAM,
      LRESULT,
      POINT,
      RECT,
      WPARAM,
   },
   Graphics::{
      Dwm::{
         DWMWA_BORDER_COLOR,
         DWMWA_COLOR_NONE,
         DWMWA_EXTENDED_FRAME_BOUNDS,
         DWMWA_TRANSITIONS_FORCEDISABLED,
         DWMWA_WINDOW_CORNER_PREFERENCE,
         DWMWCP_DONOTROUND,
         DWMWCP_ROUND,
         DwmGetWindowAttribute,
         DwmSetWindowAttribute,
      },
      Gdi::{
         BeginPaint,
         EndPaint,
         InvalidateRect,
         PAINTSTRUCT,
         ScreenToClient,
         UpdateWindow,
      },
   },
   System::{
      LibraryLoader::GetModuleHandleW,
      Threading::{
         AttachThreadInput,
         GetCurrentProcessId,
         GetCurrentThreadId,
      },
   },
   UI::{
      Accessibility::{
         HWINEVENTHOOK,
         SetWinEventHook,
         UnhookWinEvent,
      },
      HiDpi::{
         DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
         GetDpiForWindow,
         SetThreadDpiAwarenessContext,
      },
      Input::KeyboardAndMouse::{
         EnableWindow,
         IsWindowEnabled,
         ReleaseCapture,
         SetCapture,
         SetFocus,
         TME_LEAVE,
         TRACKMOUSEEVENT,
         TrackMouseEvent,
      },
      WindowsAndMessaging::{
         CS_DBLCLKS,
         CallNextHookEx,
         CreateWindowExW,
         DefWindowProcW,
         DestroyWindow,
         DispatchMessageW,
         EVENT_OBJECT_LOCATIONCHANGE,
         EVENT_OBJECT_SHOW,
         EVENT_SYSTEM_FOREGROUND,
         GW_OWNER,
         GWL_EXSTYLE,
         GetClientRect,
         GetForegroundWindow,
         GetMessageW,
         GetWindow,
         GetWindowLongPtrW,
         GetWindowRect,
         GetWindowThreadProcessId,
         HC_ACTION,
         HHOOK,
         HTCAPTION,
         HTCLIENT,
         HWND_MESSAGE,
         IDC_ARROW,
         IDC_HAND,
         IDC_IBEAM,
         IsIconic,
         IsWindowVisible,
         IsZoomed,
         KillTimer,
         LoadCursorW,
         MSG,
         OBJID_WINDOW,
         PM_REMOVE,
         PostMessageW,
         PostQuitMessage,
         RegisterClassExW,
         SC_MINIMIZE,
         SC_RESTORE,
         SW_HIDE,
         SW_MAXIMIZE,
         SW_MINIMIZE,
         SW_RESTORE,
         SW_SHOWNA,
         SWP_ASYNCWINDOWPOS,
         SWP_NOACTIVATE,
         SWP_NOOWNERZORDER,
         SWP_NOSIZE,
         SWP_NOZORDER,
         SetCursor,
         SetForegroundWindow,
         SetTimer,
         SetWindowPos,
         SetWindowsHookExW,
         ShowWindow,
         ShowWindowAsync,
         TranslateMessage,
         UnhookWindowsHookEx,
         WH_GETMESSAGE,
         WINEVENT_OUTOFCONTEXT,
         WM_APP,
         WM_CHAR,
         WM_CLOSE,
         WM_DESTROY,
         WM_DPICHANGED,
         WM_ENTERSIZEMOVE,
         WM_ERASEBKGND,
         WM_EXITSIZEMOVE,
         WM_KILLFOCUS,
         WM_LBUTTONDBLCLK,
         WM_LBUTTONDOWN,
         WM_LBUTTONUP,
         WM_MOUSEMOVE,
         WM_MOUSEWHEEL,
         WM_MOVE,
         WM_NCHITTEST,
         WM_NCLBUTTONDBLCLK,
         WM_PAINT,
         WM_SETCURSOR,
         WM_SETFOCUS,
         WM_SYSCHAR,
         WM_SYSCOMMAND,
         WM_TIMER,
         WNDCLASSEXW,
         WS_EX_TOOLWINDOW,
         WS_POPUP,
      },
   },
};

use super::{
   KEEPER,
   field::Wish,
   scene::{
      Backdrop,
      Sheet,
      Spot,
      View,
      picture_of,
      shaken,
   },
   with_state,
};
use crate::{
   os,
   threads,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const LOOK: usize = 1;
const CARET: usize = 2;
const SHAKE: usize = 3;
const LOOK_MS: u32 = 1000;
const CARET_MS: u32 = 530;
const SHAKE_MS: u32 = 10;
const NAME: &str = "VelacordLock\0";
const TITLE: &str = "Discord\0";

#[derive(Clone, Copy)]
pub enum Order {
   Redraw,
   Leave,
}

struct Cover {
   window:   HWND,
   owner:    HWND,
   place:    Place,
   scale:    f32,
   picture:  Option<PathBuf>,
   backdrop: Option<Backdrop>,
   sheet:    Option<Sheet>,
   over:     Option<Spot>,
   down:     Option<Spot>,
   focused:  bool,
   caret:    bool,
   carried:  Option<[i32; 2]>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Place {
   area:   [i32; 4],
   zoomed: bool,
}

type Decoded = (Option<PathBuf>, Rc<RgbImage>);

thread_local! {
   static COVERS: RefCell<Vec<Cover>> = const { RefCell::new(Vec::new()) };
   static PICTURE: RefCell<Option<Decoded>> = const { RefCell::new(None) };
   static LISTENS: RefCell<Vec<(u32, HHOOK)>> = const { RefCell::new(Vec::new()) };
}

pub fn tell(order: Order) {
   let keeper = KEEPER.load(Ordering::Acquire);
   if keeper != 0 {
      let keeper = ptr::with_exposed_provenance_mut(keeper.cast_unsigned());
      unsafe { PostMessageW(keeper, WM_APP + order as u32, 0, 0) };
   }
}

pub fn run(ready: &mpsc::Sender<bool>) {
   unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
   let keeper = has_class().then(|| new_window(0, [0; 4], HWND_MESSAGE));
   let Some(keeper) = keeper.filter(|keeper| !keeper.is_null()) else {
      log::warn!("lock screen: Windows gives it no window");
      if ready.send(false).is_err() {
         log::debug!("lock screen: nobody waited for it");
      }
      return;
   };
   let number = keeper.expose_provenance().cast_signed();
   KEEPER.store(number, Ordering::Release);
   let watches = [
      watch(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
      watch(EVENT_OBJECT_SHOW, EVENT_OBJECT_LOCATIONCHANGE),
   ];
   unsafe { SetTimer(keeper, LOOK, LOOK_MS, None) };
   if ready.send(true).is_err() {
      log::debug!("lock screen: nobody waited for it");
   }
   follow();
   let mut message = MSG::default();
   while unsafe { GetMessageW(&raw mut message, ptr::null_mut(), 0, 0) } > 0 {
      unsafe {
         TranslateMessage(&raw const message);
         DispatchMessageW(&raw const message);
      }
   }
   for hook in watches {
      unsafe { UnhookWinEvent(hook) };
   }
   leave();
   let ours = KEEPER.compare_exchange(number, 0, Ordering::AcqRel, Ordering::Acquire);
   if ours.is_err() {
      log::debug!("lock screen: the next one is already there");
   }
   unsafe { DestroyWindow(keeper) };
}

fn watch(first: u32, last: u32) -> HWINEVENTHOOK {
   unsafe {
      SetWinEventHook(
         first,
         last,
         ptr::null_mut(),
         Some(noticed),
         GetCurrentProcessId(),
         0,
         WINEVENT_OUTOFCONTEXT,
      )
   }
}

fn letters(text: &str) -> Vec<u16> {
   text.encode_utf16().collect()
}

fn has_class() -> bool {
   static MADE: OnceLock<bool> = OnceLock::new();
   *MADE.get_or_init(|| {
      let name = letters(NAME);
      let class = WNDCLASSEXW {
         cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or(0),
         style: CS_DBLCLKS,
         lpfnWndProc: Some(answered),
         hInstance: unsafe { GetModuleHandleW(ptr::null()) },
         lpszClassName: name.as_ptr(),
         ..WNDCLASSEXW::default()
      };
      unsafe { RegisterClassExW(&raw const class) != 0 }
   })
}

fn new_window(style: u32, [left, top, right, bottom]: [i32; 4], owner: HWND) -> HWND {
   let (name, title) = (letters(NAME), letters(TITLE));
   unsafe {
      CreateWindowExW(
         WS_EX_TOOLWINDOW,
         name.as_ptr(),
         title.as_ptr(),
         style,
         left,
         top,
         right - left,
         bottom - top,
         owner,
         ptr::null_mut(),
         GetModuleHandleW(ptr::null()),
         ptr::null(),
      )
   }
}

fn is_page(window: HWND) -> bool {
   let floats = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) }.cast_unsigned();
   os::belongs_to_discord(window)
      && floats & WS_EX_TOOLWINDOW as usize == 0
      && unsafe { GetWindow(window, GW_OWNER) }.is_null()
}

fn is_seen(window: HWND) -> bool {
   unsafe { IsWindowVisible(window) != 0 && IsIconic(window) == 0 }
}

fn place_of(owner: HWND) -> Option<Place> {
   let mut frame = RECT::default();
   let size = u32::try_from(size_of::<RECT>()).ok()?;
   let found = unsafe {
      DwmGetWindowAttribute(
         owner,
         DWMWA_EXTENDED_FRAME_BOUNDS.cast_unsigned(),
         (&raw mut frame).cast(),
         size,
      ) == 0
         || GetWindowRect(owner, &raw mut frame) != 0
   };
   let area = [frame.left, frame.top, frame.right, frame.bottom];
   (found && frame.right > frame.left && frame.bottom > frame.top).then(|| {
      Place {
         area,
         zoomed: unsafe { IsZoomed(owner) } != 0,
      }
   })
}

fn scale_of(window: HWND) -> f32 {
   let dots = unsafe { GetDpiForWindow(window) }.clamp(96, 960);
   f32::from(u16::try_from(dots).unwrap_or(96)) / 96.0
}

fn dress(window: HWND, zoomed: bool) {
   let corners = if zoomed {
      DWMWCP_DONOTROUND
   } else {
      DWMWCP_ROUND
   };
   let wishes = [
      (DWMWA_WINDOW_CORNER_PREFERENCE, corners.cast_unsigned()),
      (DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE),
      (DWMWA_TRANSITIONS_FORCEDISABLED, 1),
   ];
   for (what, value) in wishes {
      unsafe { DwmSetWindowAttribute(window, what.cast_unsigned(), (&raw const value).cast(), 4) };
   }
}

fn with_cover<T>(window: HWND, change: impl FnOnce(&mut Cover) -> T) -> Option<T> {
   COVERS.with_borrow_mut(|covers| {
      let cover = covers.iter_mut().find(|cover| cover.window == window)?;
      Some(change(cover))
   })
}

fn follow() {
   if !super::is_on() {
      unsafe { PostQuitMessage(0) };
      return;
   }
   let mut pages = Vec::new();
   os::each_window(|window| {
      if is_page(window) {
         pages.push(window);
      }
   });
   for owner in pages {
      let there = COVERS.with_borrow(|covers| {
         let cover = covers.iter().find(|cover| cover.owner == owner)?;
         Some((cover.window, cover.place, cover.carried.is_some()))
      });
      let place = is_seen(owner).then(|| place_of(owner)).flatten();
      match (there, place) {
         (None, Some(place)) => cover(owner, place),
         (Some((window, before, carried)), Some(place)) => {
            if place != before && !carried {
               move_to(window, place);
            }
            unsafe {
               if IsWindowVisible(window) == 0 {
                  ShowWindow(window, SW_SHOWNA);
               }
               if IsWindowEnabled(owner) != 0 {
                  EnableWindow(owner, 0);
               }
               if GetForegroundWindow() == owner {
                  focus(window, owner);
               }
            }
         },
         (Some((window, ..)), None) => unsafe {
            if IsWindowVisible(owner) == 0 && IsWindowVisible(window) != 0 {
               ShowWindow(window, SW_HIDE);
            }
            if IsWindowEnabled(owner) == 0 {
               EnableWindow(owner, 1);
            }
         },
         (None, None) => {},
      }
   }
}

fn listen(owner: HWND) {
   let thread = unsafe { GetWindowThreadProcessId(owner, ptr::null_mut()) };
   LISTENS.with_borrow_mut(|listens| {
      if listens.iter().any(|&(listened, _)| listened == thread) {
         return;
      }
      let hook =
         unsafe { SetWindowsHookExW(WH_GETMESSAGE, Some(overheard), ptr::null_mut(), thread) };
      if hook.is_null() {
         log::warn!("lock screen: the taskbar can't minimize Discord while it is locked");
      } else {
         listens.push((thread, hook));
      }
   });
}

unsafe extern "system" fn overheard(code: i32, removed: WPARAM, message: LPARAM) -> LRESULT {
   if code == HC_ACTION.cast_signed() && removed == PM_REMOVE as WPARAM {
      let message = unsafe { (message as *const MSG).as_ref() };
      let asked = message.filter(|message| {
         message.message == WM_SYSCOMMAND && unsafe { IsWindowEnabled(message.hwnd) } == 0
      });
      if let Some(asked) = asked {
         match u32::try_from(asked.wParam & 0xFFF0).unwrap_or(0) {
            SC_MINIMIZE => unsafe { ShowWindowAsync(asked.hwnd, SW_MINIMIZE) },
            SC_RESTORE => unsafe { ShowWindowAsync(asked.hwnd, SW_RESTORE) },
            _ => 0,
         };
      }
   }
   unsafe { CallNextHookEx(ptr::null_mut(), code, removed, message) }
}

fn cover(owner: HWND, place: Place) {
   let window = new_window(WS_POPUP, place.area, owner);
   if window.is_null() {
      log::warn!("lock screen: a window of Discord can't be covered");
      return;
   }
   listen(owner);
   dress(window, place.zoomed);
   COVERS.with_borrow_mut(|covers| {
      covers.push(Cover {
         window,
         owner,
         place,
         scale: scale_of(owner),
         picture: None,
         backdrop: None,
         sheet: None,
         over: None,
         down: None,
         focused: false,
         caret: false,
         carried: None,
      });
   });
   unsafe {
      ShowWindow(window, SW_SHOWNA);
      UpdateWindow(window);
      let in_front = GetForegroundWindow() == owner;
      EnableWindow(owner, 0);
      if in_front {
         focus(window, owner);
      }
   }
}

fn move_to(window: HWND, place: Place) {
   with_cover(window, |cover| {
      cover.place = place;
      cover.scale = scale_of(cover.owner);
   });
   dress(window, place.zoomed);
   let [left, top, right, bottom] = place.area;
   unsafe {
      SetWindowPos(
         window,
         ptr::null_mut(),
         left,
         top,
         right - left,
         bottom - top,
         SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
      );
   }
   redraw(window);
}

fn focus(window: HWND, owner: HWND) {
   unsafe {
      SetForegroundWindow(window);
      if GetForegroundWindow() != window {
         let (ours, theirs) = (
            GetCurrentThreadId(),
            GetWindowThreadProcessId(owner, ptr::null_mut()),
         );
         let joined = AttachThreadInput(ours, theirs, 1) != 0;
         SetForegroundWindow(window);
         if joined {
            AttachThreadInput(ours, theirs, 0);
         }
      }
      SetFocus(window);
   }
}

fn leave() {
   let covers = COVERS.take();
   let front = unsafe { GetForegroundWindow() };
   for cover in &covers {
      unsafe {
         EnableWindow(cover.owner, 1);
         DestroyWindow(cover.window);
         if front == cover.window {
            SetForegroundWindow(cover.owner);
         }
      }
   }
   for (_, hook) in LISTENS.take() {
      unsafe { UnhookWindowsHookEx(hook) };
   }
   PICTURE.set(None);
}

fn redraw(window: HWND) {
   unsafe { InvalidateRect(window, ptr::null(), 0) };
}

fn redraw_all() {
   let windows =
      COVERS.with_borrow(|covers| covers.iter().map(|cover| cover.window).collect::<Vec<_>>());
   let shakes = with_state(|state| state.shaken.is_some()).unwrap_or(false);
   for window in windows {
      if shakes {
         unsafe { SetTimer(window, SHAKE, SHAKE_MS, None) };
      }
      redraw(window);
   }
}

unsafe extern "system" fn noticed(
   _: HWINEVENTHOOK,
   event: u32,
   window: HWND,
   object: i32,
   child: i32,
   _: u32,
   _: u32,
) {
   if object != OBJID_WINDOW || child != 0 || window.is_null() {
      return;
   }
   let done = panic::catch_unwind(AssertUnwindSafe(|| {
      if event == EVENT_SYSTEM_FOREGROUND {
         let covering = COVERS.with_borrow(|covers| {
            let cover = covers.iter().find(|cover| cover.owner == window)?;
            Some(cover.window)
         });
         if let Some(covering) = covering.filter(|_| is_seen(window)) {
            focus(covering, window);
         }
      }
      if os::belongs_to_discord(window) {
         follow();
      }
   }));
   if done.is_err() {
      log::error!("lock screen: following a window failed");
   }
}

fn paint(window: HWND) {
   let mut about = PAINTSTRUCT::default();
   let dc = unsafe { BeginPaint(window, &raw mut about) };
   if dc.is_null() {
      return;
   }
   let mut size = RECT::default();
   unsafe { GetClientRect(window, &raw mut size) };
   let size = [size.right, size.bottom];
   let state = with_state(|state| {
      let shift = state
         .shaken
         .and_then(|since| shaken(since.elapsed().as_millis()));
      if shift.is_none() {
         state.shaken = None;
      }
      let view = View {
         count:   state.field.count(),
         whole:   state.field.is_whole(),
         text:    state.text.clone(),
         mood:    state.mood,
         focused: false,
         caret:   false,
         over:    None,
         down:    false,
         shift:   shift.unwrap_or(0.0),
         zoomed:  false,
      };
      (Arc::clone(&state.face), view)
   });
   if let Some((face, view)) = state
      && size[0] > 0
      && size[1] > 0
   {
      with_cover(window, |cover| {
         let view = View {
            focused: cover.focused,
            caret: cover.caret,
            over: cover.over,
            down: cover.down.is_some() && cover.down == cover.over,
            zoomed: cover.place.zoomed,
            ..view
         };
         cover.make_ready(&face, size);
         if let Some((backdrop, sheet)) = cover.backdrop.as_ref().zip(cover.sheet.as_mut()) {
            backdrop.draw(sheet, &face, &view);
            sheet.show_on(dc);
         }
      });
   }
   unsafe { EndPaint(window, &raw const about) };
}

impl Cover {
   fn make_ready(&mut self, face: &LockFace, size: [i32; 2]) {
      let fits = self.backdrop.as_ref().is_some_and(|backdrop| {
         let same_scale = (backdrop.plan.scale() - self.scale).abs() < f32::EPSILON;
         backdrop.size == size && same_scale && self.picture == face.picture
      });
      if fits {
         return;
      }
      let picture = decoded(face);
      let is_own = face.picture.is_some();
      self.backdrop = Some(Backdrop::new(&picture, is_own, size, self.scale));
      self.picture.clone_from(&face.picture);
      if self.sheet.as_ref().is_none_or(|sheet| sheet.size != size) {
         self.sheet = Sheet::new(size);
      }
   }

   fn spot(&self, x: f32, y: f32) -> Option<Spot> {
      self.backdrop.as_ref()?.plan.at(x, y)
   }

   fn is_in_bar(&self, y: f32) -> bool {
      let bar = self.backdrop.as_ref().map(|backdrop| backdrop.plan.bar);
      bar.is_some_and(|bar| y < bar)
   }
}

fn decoded(face: &LockFace) -> Rc<RgbImage> {
   PICTURE.with_borrow_mut(|kept| {
      let fits = kept.as_ref().filter(|(path, _)| *path == face.picture);
      if let Some((_, picture)) = fits {
         return Rc::clone(picture);
      }
      let picture = Rc::new(picture_of(face));
      *kept = Some((face.picture.clone(), Rc::clone(&picture)));
      picture
   })
}

fn typed(window: HWND, unit: u16) {
   let wish = with_state(|state| {
      if state.mood == LockMood::Lost && unit == 0x0D {
         return Some(None);
      }
      if !state.takes_keys() {
         return None;
      }
      let wish = state.field.key(unit);
      if wish == Wish::Redraw {
         state.mood = LockMood::Quiet;
         state.text.clear();
      }
      Some(Some(wish))
   });
   match wish.flatten() {
      Some(None) => restart(),
      Some(Some(Wish::Submit)) => super::submit(),
      Some(Some(Wish::Paste)) => {
         if let Some(text) = phoenix_ui_desktop::clipboard_text() {
            with_state(|state| state.field.paste(&text));
         }
      },
      Some(Some(Wish::Redraw)) => {},
      Some(Some(Wish::Nothing)) | None => return,
   }
   with_cover(window, |cover| cover.caret = cover.focused);
   if with_cover(window, |cover| cover.focused) == Some(true) {
      unsafe { SetTimer(window, CARET, CARET_MS, None) };
   }
   redraw_all();
}

fn restart() {
   if let Err(err) = threads::spawn("velacord-restart", super::restart) {
      log::warn!("lock screen: {err}");
   }
}

fn toggle_size(owner: HWND) {
   unsafe {
      let wish = if IsZoomed(owner) == 0 {
         SW_MAXIMIZE
      } else {
         SW_RESTORE
      };
      ShowWindowAsync(owner, wish);
   }
}

fn act(owner: HWND, spot: Spot) {
   match spot {
      Spot::Field => {},
      Spot::Button => {
         if with_state(|state| state.mood == LockMood::Lost) == Some(true) {
            restart();
         } else {
            super::submit();
            redraw_all();
         }
      },
      Spot::Shrink => {
         unsafe { ShowWindowAsync(owner, SW_MINIMIZE) };
      },
      Spot::Grow => toggle_size(owner),
      Spot::Close => {
         unsafe { PostMessageW(owner, WM_CLOSE, 0, 0) };
      },
   }
}

#[expect(
   clippy::cast_precision_loss,
   reason = "pixels of a window stay far below 2^24"
)]
fn point(lparam: LPARAM) -> (f32, f32) {
   let [x, y] = halves(lparam);
   (x as f32, y as f32)
}

fn halves(lparam: LPARAM) -> [i32; 2] {
   let bytes = lparam.to_le_bytes();
   [[bytes[0], bytes[1]], [bytes[2], bytes[3]]].map(|half| i32::from(i16::from_le_bytes(half)))
}

fn hovered(window: HWND, over: Option<Spot>) {
   let changed = with_cover(window, |cover| {
      let changed = cover.over != over;
      cover.over = over;
      changed
   });
   if changed == Some(true) {
      redraw(window);
   }
}

fn hit(window: HWND, lparam: LPARAM) -> LRESULT {
   let [x, y] = halves(lparam);
   let mut place = POINT { x, y };
   unsafe { ScreenToClient(window, &raw mut place) };
   #[expect(
      clippy::cast_precision_loss,
      reason = "pixels of a window stay far below 2^24"
   )]
   let (x, y) = (place.x as f32, place.y as f32);
   let carries = with_cover(window, |cover| {
      !cover.place.zoomed && cover.is_in_bar(y) && cover.spot(x, y).is_none()
   });
   let part = if carries == Some(true) {
      HTCAPTION
   } else {
      HTCLIENT
   };
   part as LRESULT
}

fn carry(window: HWND, starts: bool) {
   let owner = with_cover(window, |cover| cover.owner);
   let Some(owner) = owner else {
      return;
   };
   let (mut ours, mut theirs) = (RECT::default(), RECT::default());
   unsafe {
      GetWindowRect(window, &raw mut ours);
      GetWindowRect(owner, &raw mut theirs);
   }
   if starts {
      let apart = [theirs.left - ours.left, theirs.top - ours.top];
      with_cover(window, |cover| cover.carried = Some(apart));
   } else if let Some([x, y]) = with_cover(window, |cover| cover.carried).flatten() {
      unsafe {
         SetWindowPos(
            owner,
            ptr::null_mut(),
            ours.left + x,
            ours.top + y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
         )
      };
   }
}

fn pointer(over: Option<Spot>) {
   let shape = match over {
      Some(Spot::Field) => IDC_IBEAM,
      Some(Spot::Button) => IDC_HAND,
      _ => IDC_ARROW,
   };
   unsafe { SetCursor(LoadCursorW(ptr::null_mut(), shape)) };
}

fn answer(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
   const REDRAW: u32 = WM_APP + Order::Redraw as u32;
   const LEAVE: u32 = WM_APP + Order::Leave as u32;
   match message {
      REDRAW => redraw_all(),
      LEAVE => follow(),
      WM_TIMER => {
         match wparam {
            LOOK => follow(),
            CARET => {
               with_cover(window, |cover| cover.caret = cover.focused && !cover.caret);
               redraw(window);
            },
            SHAKE => {
               if with_state(|state| state.shaken.is_some()) != Some(true) {
                  unsafe { KillTimer(window, SHAKE) };
               }
               redraw(window);
            },
            _ => {},
         }
      },
      WM_PAINT => paint(window),
      WM_ERASEBKGND => return Some(1),
      WM_CHAR => typed(window, u16::try_from(wparam).unwrap_or(0)),
      WM_SETFOCUS | WM_KILLFOCUS => {
         let focused = message == WM_SETFOCUS;
         with_cover(window, |cover| {
            (cover.focused, cover.caret) = (focused, focused)
         });
         unsafe {
            if focused {
               SetTimer(window, CARET, CARET_MS, None);
            } else {
               KillTimer(window, CARET);
            }
         }
         redraw(window);
      },
      WM_MOUSEMOVE => {
         let (x, y) = point(lparam);
         let over = with_cover(window, |cover| cover.spot(x, y)).flatten();
         hovered(window, over);
         let mut wish = TRACKMOUSEEVENT {
            cbSize:      u32::try_from(size_of::<TRACKMOUSEEVENT>()).unwrap_or(0),
            dwFlags:     TME_LEAVE,
            hwndTrack:   window,
            dwHoverTime: 0,
         };
         unsafe { TrackMouseEvent(&raw mut wish) };
      },
      WM_MOUSELEAVE => hovered(window, None),
      WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
         let (x, y) = point(lparam);
         let pressed = with_cover(window, |cover| {
            cover.down = cover.spot(x, y);
            let is_bar = cover.down.is_none() && cover.is_in_bar(y);
            (is_bar, cover.owner)
         });
         if message == WM_LBUTTONDBLCLK
            && let Some((true, owner)) = pressed
         {
            toggle_size(owner);
         }
         unsafe { SetCapture(window) };
         redraw(window);
      },
      WM_LBUTTONUP => {
         let (x, y) = point(lparam);
         unsafe { ReleaseCapture() };
         let chosen = with_cover(window, |cover| {
            let down = cover.down.take()?;
            (cover.spot(x, y) == Some(down)).then_some((cover.owner, down))
         });
         redraw(window);
         if let Some((owner, spot)) = chosen.flatten() {
            act(owner, spot);
         }
      },
      WM_NCHITTEST => return Some(hit(window, lparam)),
      WM_NCLBUTTONDBLCLK => {
         if let Some(owner) = with_cover(window, |cover| cover.owner) {
            toggle_size(owner);
         }
      },
      WM_SETCURSOR if halves(lparam)[0] == HTCLIENT.cast_signed() => {
         pointer(with_cover(window, |cover| cover.over).flatten());
         return Some(1);
      },
      WM_ENTERSIZEMOVE => carry(window, true),
      WM_MOVE => carry(window, false),
      WM_EXITSIZEMOVE => {
         carry(window, false);
         with_cover(window, |cover| cover.carried = None);
         follow();
      },
      WM_CLOSE => {
         if let Some(owner) = with_cover(window, |cover| cover.owner) {
            act(owner, Spot::Close);
         }
      },
      WM_SYSCHAR | WM_MOUSEWHEEL | WM_DPICHANGED => {},
      WM_DESTROY => {
         COVERS.with_borrow_mut(|covers| covers.retain(|cover| cover.window != window));
      },
      _ => return None,
   }
   Some(0)
}

unsafe extern "system" fn answered(
   window: HWND,
   message: u32,
   wparam: WPARAM,
   lparam: LPARAM,
) -> LRESULT {
   let answer = panic::catch_unwind(AssertUnwindSafe(|| answer(window, message, wparam, lparam)));
   match answer {
      Ok(Some(answer)) => answer,
      Ok(None) => unsafe { DefWindowProcW(window, message, wparam, lparam) },
      Err(_) => 0,
   }
}
