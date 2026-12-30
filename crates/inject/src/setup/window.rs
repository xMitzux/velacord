use std::{
   cell::RefCell,
   ptr,
   sync::mpsc::Receiver,
   time::{
      Duration,
      Instant,
   },
};

use windows_sys::Win32::{
   Foundation::{
      HWND,
      LPARAM,
      LRESULT,
      RECT,
      WPARAM,
   },
   Graphics::{
      Dwm::{
         DWMWA_USE_IMMERSIVE_DARK_MODE,
         DWMWA_WINDOW_CORNER_PREFERENCE,
         DWMWCP_ROUND,
         DwmSetWindowAttribute,
      },
      Gdi::{
         BeginPaint,
         EndPaint,
         HDC,
         InvalidateRect,
         PAINTSTRUCT,
         ScreenToClient,
      },
   },
   System::LibraryLoader::GetModuleHandleW,
   UI::{
      Controls::WM_MOUSELEAVE,
      HiDpi::{
         DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
         GetDpiForSystem,
         SetThreadDpiAwarenessContext,
      },
      Input::KeyboardAndMouse::{
         GetKeyState,
         ReleaseCapture,
         SetCapture,
         TME_LEAVE,
         TRACKMOUSEEVENT,
         TrackMouseEvent,
         VK_DOWN,
         VK_ESCAPE,
         VK_LEFT,
         VK_RETURN,
         VK_RIGHT,
         VK_SHIFT,
         VK_SPACE,
         VK_TAB,
         VK_UP,
      },
      WindowsAndMessaging::{
         CREATESTRUCTW,
         CW_USEDEFAULT,
         CreateWindowExW,
         DefWindowProcW,
         DestroyWindow,
         DispatchMessageW,
         GetForegroundWindow,
         GetMessageW,
         HTCAPTION,
         HTCLIENT,
         IDC_ARROW,
         IsIconic,
         LoadCursorW,
         LoadIconW,
         MSG,
         PRF_CLIENT,
         PostQuitMessage,
         RegisterClassExW,
         SPI_GETCLIENTAREAANIMATION,
         SPI_GETWORKAREA,
         SW_HIDE,
         SW_MINIMIZE,
         SW_SHOWDEFAULT,
         SWP_FRAMECHANGED,
         SWP_NOACTIVATE,
         SWP_NOMOVE,
         SWP_NOZORDER,
         SetTimer,
         SetWindowPos,
         SetWindowTextW,
         ShowWindow,
         SystemParametersInfoW,
         TranslateMessage,
         WM_CLOSE,
         WM_DESTROY,
         WM_DPICHANGED,
         WM_ERASEBKGND,
         WM_KEYDOWN,
         WM_LBUTTONDOWN,
         WM_LBUTTONUP,
         WM_MOUSEMOVE,
         WM_NCACTIVATE,
         WM_NCCALCSIZE,
         WM_NCHITTEST,
         WM_PAINT,
         WM_PRINTCLIENT,
         WM_TIMER,
         WNDCLASSEXW,
         WS_CAPTION,
         WS_MINIMIZEBOX,
         WS_SYSMENU,
      },
   },
};

use super::{
   Job,
   News,
   paint::{
      Engine,
      Picture,
   },
   scene::{
      self,
      Control,
      Page,
      Press,
      Scene,
      View,
   },
   stopped,
   surface::Surface,
};
use crate::process::wide;

const SKY: &[u8] = include_bytes!("../../sky.jpg");
const CLASS: &str = "VelacordSetup";
const FRAME: u32 = 33;
const FADE: Duration = Duration::from_millis(220);
const STEP: Duration = Duration::from_millis(450);
const FASTEST: f32 = 1.8;
const LOADING: &str = "Downloading Velacord";
const CHECKING: &str = "Checking the signature";
const PLACING: &str = "Adding the shortcuts";

thread_local! {
   static SETUP: RefCell<Option<Setup>> = const { RefCell::new(None) };
}

struct Setup {
   job:      Job,
   view:     View,
   sky:      Picture,
   scene:    Scene,
   frame:    Surface,
   before:   Surface,
   turned:   Option<Instant>,
   controls: Vec<Control>,
   scale:    f32,
   news:     Option<Receiver<News>>,
   placing:  bool,
   next:     Option<Page>,
   stepped:  Instant,
   drawn:    Instant,
   opened:   Instant,
   lively:   bool,
   said:     String,
   open:     bool,
   _engine:  Engine,
}

#[derive(Clone, Copy)]
enum After {
   Nothing,
   Shrink,
   Close,
}

pub fn show(job: Job, picked: usize) -> Option<bool> {
   unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
   let scale = scale_for(unsafe { GetDpiForSystem() });
   let setup = Setup::new(job, picked, scale)?;
   SETUP.set(Some(setup));
   let made = open_window(scale);
   if made.is_none() {
      SETUP.take();
      return None;
   }
   let mut message = MSG::default();
   while unsafe { GetMessageW(&raw mut message, ptr::null_mut(), 0, 0) } > 0 {
      unsafe {
         TranslateMessage(&raw const message);
         DispatchMessageW(&raw const message);
      }
   }
   let setup = SETUP.take()?;
   setup.job.stop();
   if let Some(news) = &setup.news {
      while let Ok(said) = news.recv_timeout(Duration::from_secs(8)) {
         if matches!(said, News::Installed { .. } | News::Failed { .. }) {
            break;
         }
      }
   }
   Some(setup.open)
}

fn work_area() -> RECT {
   let mut area = RECT::default();
   unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0) };
   area
}

fn scale_for(dpi: u32) -> f32 {
   let area = work_area();
   let wide = (area.right - area.left) as f32 / (scene::WIDE + 20.0);
   let high = (area.bottom - area.top) as f32 / (scene::HIGH + 20.0);
   let wanted = dpi.max(96) as f32 / 96.0;
   if wide > 0.4 && high > 0.4 {
      wanted.min(wide).min(high)
   } else {
      wanted
   }
}

fn open_window(scale: f32) -> Option<HWND> {
   let (name, title) = (wide(CLASS), wide("Velacord"));
   let [across, down] = [scene::WIDE, scene::HIGH].map(|side| (side * scale).round() as i32);
   let area = work_area();
   let middle = |from: i32, to: i32, size: i32| {
      if to > from {
         from + (to - from - size) / 2
      } else {
         CW_USEDEFAULT
      }
   };
   unsafe {
      let instance = GetModuleHandleW(ptr::null());
      let class = WNDCLASSEXW {
         cbSize: size_of::<WNDCLASSEXW>() as u32,
         lpfnWndProc: Some(answer),
         hInstance: instance,
         hIcon: LoadIconW(instance, ptr::without_provenance(1)),
         hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
         lpszClassName: name.as_ptr(),
         ..WNDCLASSEXW::default()
      };
      RegisterClassExW(&raw const class);
      let window = CreateWindowExW(
         0,
         name.as_ptr(),
         title.as_ptr(),
         WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
         middle(area.left, area.right, across),
         middle(area.top, area.bottom, down),
         across,
         down,
         ptr::null_mut(),
         ptr::null_mut(),
         instance,
         ptr::null::<CREATESTRUCTW>().cast(),
      );
      if window.is_null() {
         return None;
      }
      for (what, value) in [
         (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND),
         (DWMWA_USE_IMMERSIVE_DARK_MODE, 1),
      ] {
         let value: i32 = value;
         DwmSetWindowAttribute(
            window,
            what as u32,
            (&raw const value).cast(),
            size_of::<i32>() as u32,
         );
      }
      SetWindowPos(
         window,
         ptr::null_mut(),
         0,
         0,
         across,
         down,
         SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER,
      );
      SetTimer(window, 1, FRAME, None);
      ShowWindow(window, SW_SHOWDEFAULT);
      Some(window)
   }
}

unsafe extern "system" fn answer(
   window: HWND,
   message: u32,
   wparam: WPARAM,
   lparam: LPARAM,
) -> LRESULT {
   let pass = || unsafe { DefWindowProcW(window, message, wparam, lparam) };
   match message {
      WM_NCCALCSIZE => 0,
      WM_NCACTIVATE => unsafe { DefWindowProcW(window, message, wparam, -1) },
      WM_ERASEBKGND => 1,
      WM_NCHITTEST => hit(window, lparam) as LRESULT,
      WM_PAINT => {
         let mut paint = PAINTSTRUCT::default();
         let hdc = unsafe { BeginPaint(window, &raw mut paint) };
         with(|setup| setup.paint(hdc));
         unsafe { EndPaint(window, &raw const paint) };
         0
      },
      WM_PRINTCLIENT if lparam & PRF_CLIENT as isize != 0 => {
         with(|setup| setup.paint(wparam as HDC));
         0
      },
      WM_TIMER => {
         tick(window);
         0
      },
      WM_MOUSEMOVE => {
         let mut leave = TRACKMOUSEEVENT {
            cbSize:      size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags:     TME_LEAVE,
            hwndTrack:   window,
            dwHoverTime: 0,
         };
         unsafe { TrackMouseEvent(&raw mut leave) };
         point_at(window, |setup| setup.control_at(lparam));
         0
      },
      WM_MOUSELEAVE => {
         point_at(window, |_| None);
         0
      },
      WM_LBUTTONDOWN => {
         unsafe { SetCapture(window) };
         with(|setup| {
            setup.view.down = true;
            setup.view.focus = None;
         });
         point_at(window, |setup| setup.control_at(lparam));
         redraw(window);
         0
      },
      WM_LBUTTONUP => {
         unsafe { ReleaseCapture() };
         let after = with(|setup| {
            let held = setup.view.over.filter(|_| setup.view.down);
            setup.view.down = false;
            held
               .filter(|&press| setup.control_at(lparam) == Some(press))
               .map_or(After::Nothing, |press| setup.press(press))
         });
         finish(window, after);
         0
      },
      WM_KEYDOWN => {
         let after = with(|setup| setup.key(wparam as u16));
         finish(window, after);
         0
      },
      WM_DPICHANGED => {
         let scale = scale_for((wparam & 0xFFFF) as u32);
         with(|setup| setup.resize(scale));
         let [across, down] = [scene::WIDE, scene::HIGH].map(|side| (side * scale).round() as i32);
         let place = unsafe { *(lparam as *const RECT) };
         unsafe {
            SetWindowPos(
               window,
               ptr::null_mut(),
               place.left,
               place.top,
               across,
               down,
               SWP_NOACTIVATE | SWP_NOZORDER,
            )
         };
         0
      },
      WM_CLOSE => {
         unsafe {
            ShowWindow(window, SW_HIDE);
            DestroyWindow(window);
         }
         0
      },
      WM_DESTROY => {
         unsafe { PostQuitMessage(0) };
         0
      },
      _ => pass(),
   }
}

fn with<T>(act: impl FnOnce(&mut Setup) -> T) -> Option<T> {
   SETUP.with(|setup| setup.try_borrow_mut().ok()?.as_mut().map(act))
}

const fn point(lparam: LPARAM) -> (i32, i32) {
   (
      (lparam & 0xFFFF) as u16 as i16 as i32,
      ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32,
   )
}

fn hit(window: HWND, lparam: LPARAM) -> u32 {
   let (x, y) = point(lparam);
   let mut at = windows_sys::Win32::Foundation::POINT { x, y };
   unsafe { ScreenToClient(window, &raw mut at) };
   with(|setup| {
      let (x, y) = (at.x as f32 / setup.scale, at.y as f32 / setup.scale);
      let free = !setup
         .controls
         .iter()
         .any(|control| control.area.holds(x, y));
      if free && y < scene::BAR {
         HTCAPTION
      } else {
         HTCLIENT
      }
   })
   .unwrap_or(HTCLIENT)
}

fn redraw(window: HWND) {
   unsafe { InvalidateRect(window, ptr::null(), 0) };
}

fn point_at(window: HWND, find: impl FnOnce(&Setup) -> Option<Press>) {
   let changed = with(|setup| {
      let over = find(setup);
      let changed = over != setup.view.over;
      setup.view.over = over;
      changed
   });
   if changed == Some(true) {
      redraw(window);
   }
}

fn finish(window: HWND, after: Option<After>) {
   match after {
      Some(After::Shrink) => unsafe {
         ShowWindow(window, SW_MINIMIZE);
      },
      Some(After::Close) => unsafe {
         ShowWindow(window, SW_HIDE);
         DestroyWindow(window);
      },
      Some(After::Nothing) | None => redraw(window),
   }
}

fn tick(window: HWND) {
   let watched = unsafe { IsIconic(window) == 0 && GetForegroundWindow() == window };
   let Some((after, title, moves)) = with(|setup| {
      let moves =
         setup.turned.is_some() || setup.view.page == Page::Loading || setup.lively && watched;
      let after = setup.advance();
      let title = setup.view.headline();
      let changed = title != setup.said;
      if changed {
         setup.said.clone_from(&title);
      }
      (after, changed.then_some(title), moves || changed)
   }) else {
      return;
   };
   if let Some(title) = title {
      let title = wide(format!("{title} - Velacord"));
      unsafe { SetWindowTextW(window, title.as_ptr()) };
   }
   if moves || matches!(after, After::Close) {
      finish(window, Some(after));
   }
}

impl Setup {
   fn new(job: Job, picked: usize, scale: f32) -> Option<Self> {
      let engine = Engine::start()?;
      let sky = Picture::read(SKY)?;
      let mut lively = 1_i32;
      unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut lively).cast(), 0) };
      let now = Instant::now();
      Some(Self {
         view: View {
            page: job.opening_page(),
            choices: job.choices(),
            picked,
            step: LOADING,
            part: 0.0,
            got: 0,
            whole: None,
            time: 0.0,
            over: None,
            down: false,
            focus: None,
         },
         scene: Scene::new(&sky, scale)?,
         frame: scene::blank(scale)?,
         before: scene::blank(scale)?,
         turned: None,
         controls: Vec::new(),
         scale,
         news: None,
         placing: false,
         next: None,
         stepped: now,
         drawn: now,
         opened: now,
         lively: lively != 0,
         said: String::new(),
         open: false,
         job,
         sky,
         _engine: engine,
      })
   }

   fn resize(&mut self, scale: f32) {
      if let (Some(scene), Some(frame), Some(before)) = (
         Scene::new(&self.sky, scale),
         scene::blank(scale),
         scene::blank(scale),
      ) {
         (self.scene, self.frame, self.before) = (scene, frame, before);
         self.scale = scale;
         self.turned = None;
      }
   }

   fn paint(&mut self, hdc: HDC) {
      self.controls = self.scene.draw(&self.frame, &self.view);
      if let Some(since) = self.turned {
         let gone = since.elapsed().as_secs_f32() / FADE.as_secs_f32();
         if gone < 1.0 {
            self.before.shine_over(&self.frame, (1.0 - gone).powi(2));
         } else {
            self.turned = None;
         }
      }
      self.frame.copy_to(hdc);
   }

   fn turn(&mut self, page: Page) {
      if self.lively {
         self.frame.copy_to(self.before.hdc);
         self.turned = Some(Instant::now());
      }
      self.view.page = page;
      self.view.over = None;
      self.view.focus = self.view.focus.and_then(|_| self.view.main());
   }

   fn control_at(&self, lparam: LPARAM) -> Option<Press> {
      let (x, y) = point(lparam);
      let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
      self
         .controls
         .iter()
         .find(|control| control.area.holds(x, y))
         .map(|control| control.press)
   }

   fn press(&mut self, press: Press) -> After {
      match press {
         Press::Pick(at) => self.view.picked = at,
         Press::Install | Press::Again => {
            self.view.part = 0.0;
            self.view.got = 0;
            self.view.whole = None;
            self.view.step = LOADING;
            self.placing = false;
            self.next = None;
            self.news = Some(self.job.install(self.view.picked));
            self.turn(Page::Loading);
         },
         Press::Restart => {
            if self.news.is_none() {
               self.news = Some(self.job.close_discord(self.view.picked));
            }
         },
         Press::Open => {
            self.open = true;
            return After::Close;
         },
         Press::Shrink => return After::Shrink,
         Press::Leave | Press::Close => return After::Close,
      }
      After::Nothing
   }

   fn key(&mut self, key: u16) -> After {
      let stops = self
         .controls
         .iter()
         .map(|control| control.press)
         .filter(|press| !matches!(press, Press::Shrink | Press::Close))
         .collect::<Vec<_>>();
      match key {
         VK_ESCAPE => return After::Close,
         VK_RETURN | VK_SPACE => {
            let main = self.view.main().filter(|_| key == VK_RETURN);
            if let Some(press) = self.view.focus.or(main) {
               return self.press(press);
            }
         },
         VK_TAB if !stops.is_empty() => {
            let back = unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0;
            let at = stops
               .iter()
               .position(|&press| Some(press) == self.view.focus);
            let last = stops.len() - 1;
            self.view.focus = Some(
               stops[match (at, back) {
                  (None, false) => 0,
                  (None, true) => last,
                  (Some(at), false) => (at + 1) % stops.len(),
                  (Some(at), true) => at.checked_sub(1).unwrap_or(last),
               }],
            );
         },
         VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN if self.view.page == Page::Ready => {
            let count = stops
               .iter()
               .filter(|press| matches!(press, Press::Pick(_)))
               .count();
            let on = matches!(key, VK_RIGHT | VK_DOWN);
            let at = if on {
               (self.view.picked + 1).min(count.saturating_sub(1))
            } else {
               self.view.picked.saturating_sub(1)
            };
            self.view.picked = at;
            self.view.focus = Some(Press::Pick(at));
         },
         _ => {},
      }
      After::Nothing
   }

   fn listen(&mut self) -> Option<After> {
      while let Some(said) = self.news.as_ref().and_then(|news| news.try_recv().ok()) {
         match said {
            News::Loading { got, whole } => {
               self.view.whole = whole.filter(|&whole| whole > 0);
               self.view.got = got;
            },
            News::Placing => self.placing = true,
            News::Installed { discord_runs } => {
               self.news = None;
               self.next = Some(if discord_runs {
                  Page::Running
               } else {
                  Page::Done
               });
            },
            News::Failed { loading, trouble } => {
               self.news = None;
               self.next = None;
               self.turn(stopped(loading, &trouble));
            },
            News::DiscordClosed => {
               self.news = None;
               self.open = true;
               return Some(After::Close);
            },
         }
      }
      None
   }

   fn advance(&mut self) -> After {
      let now = Instant::now();
      let gone = now.duration_since(self.drawn).as_secs_f32().min(0.2);
      self.drawn = now;
      if self.lively {
         self.view.time = now.duration_since(self.opened).as_secs_f32();
      }
      if let Some(after) = self.listen() {
         return after;
      }
      if self.view.page != Page::Loading {
         return After::Nothing;
      }
      let there = self.placing || self.next.is_some();
      let wanted = match self.view.whole {
         _ if there => 1.0,
         Some(whole) => self.view.got as f32 / whole as f32,
         None => 0.9 * (1.0 - (self.view.got as f32 / -2.0e7).exp()),
      };
      let step = ((wanted - self.view.part) * (1.0 - (gone * -7.0).exp()))
         .max(if wanted > self.view.part {
            gone * 0.02
         } else {
            -1.0
         })
         .min(gone / FASTEST);
      self.view.part = (self.view.part + step).min(wanted);
      if self.view.part < 0.999 || !there {
         self.stepped = now;
         return After::Nothing;
      }
      self.view.part = 1.0;
      if now.duration_since(self.stepped) < STEP {
         self.view.step = CHECKING;
      } else if now.duration_since(self.stepped) < STEP * 2 {
         self.view.step = PLACING;
      } else if let Some(page) = self.next.take() {
         self.turn(page);
      }
      After::Nothing
   }
}
