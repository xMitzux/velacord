use phoenix_runtime::{
   CoverLook,
   Denied,
   ShortcutSpec,
   StreamRefusal,
};

#[cfg(windows)]
mod windows {
   use std::{
      cell::RefCell,
      ffi::c_void,
      panic::{
         self,
         AssertUnwindSafe,
      },
      ptr,
      sync::{
         Mutex,
         OnceLock,
         PoisonError,
         mpsc,
      },
      time::Duration,
   };

   use phoenix_runtime::{
      CoverLook,
      Denied,
      ShortcutSpec,
      StreamRefusal,
   };

   const WM_DESTROY: u32 = 0x0002;
   const WM_PAINT: u32 = 0x000F;
   const WM_CLOSE: u32 = 0x0010;
   const WM_ERASEBKGND: u32 = 0x0014;
   const WM_CHAR: u32 = 0x0102;
   const WM_TIMER: u32 = 0x0113;
   const WM_HOTKEY: u32 = 0x0312;
   const WM_USER: u32 = 0x0400;
   const WM_APP: u32 = 0x8000;
   const PM_NOREMOVE: u32 = 0;
   const MOD_ALT: u32 = 0x0001;
   const MOD_CONTROL: u32 = 0x0002;
   const MOD_SHIFT: u32 = 0x0004;
   const MOD_NOREPEAT: u32 = 0x4000;
   const WS_POPUP: u32 = 0x8000_0000;
   const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
   const SW_SHOWNA: i32 = 8;
   const SWP_NOZORDER: u32 = 0x0004;
   const SWP_NOACTIVATE: u32 = 0x0010;
   const VK_CONTROL: i32 = 0x11;
   const VK_MENU: i32 = 0x12;
   const NULL_BRUSH: i32 = 5;
   const TRANSPARENT: i32 = 1;
   const DT_CENTER: u32 = 0x0001;
   const DT_VCENTER: u32 = 0x0004;
   const DT_WORDBREAK: u32 = 0x0010;
   const DT_SINGLELINE: u32 = 0x0020;
   const DT_CALCRECT: u32 = 0x0400;
   const DT_NOPREFIX: u32 = 0x0800;
   const SRCCOPY: u32 = 0x00CC_0020;
   const IDC_ARROW: usize = 32512;
   const TICK_MS: u32 = 33;
   const TIMER_ID: usize = 1;
   const MOST_TYPED: usize = 256;
   const FIRST_HOTKEY: i32 = 1;
   const LAST_HOTKEY: i32 = 0xBFFF;

   #[repr(C)]
   #[derive(Clone, Copy, Default, PartialEq, Eq)]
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
      fn RegisterHotKey(hwnd: isize, id: i32, modifiers: u32, vk: u32) -> i32;
      fn UnregisterHotKey(hwnd: isize, id: i32) -> i32;
      fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
      fn PeekMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
      fn TranslateMessage(msg: *const Msg) -> i32;
      fn DispatchMessageW(msg: *const Msg) -> isize;
      fn PostThreadMessageW(thread: u32, message: u32, wparam: usize, lparam: isize) -> i32;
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
      fn DestroyWindow(hwnd: isize) -> i32;
      fn DefWindowProcW(hwnd: isize, message: u32, wparam: usize, lparam: isize) -> isize;
      fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
      fn SetWindowPos(
         hwnd: isize,
         after: isize,
         x: i32,
         y: i32,
         cx: i32,
         cy: i32,
         flags: u32,
      ) -> i32;
      fn GetWindowRect(hwnd: isize, rect: *mut [i32; 4]) -> i32;
      fn GetClientRect(hwnd: isize, rect: *mut Rect) -> i32;
      fn IsWindow(hwnd: isize) -> i32;
      fn SetTimer(
         hwnd: isize,
         id: usize,
         elapsed: u32,
         proc: Option<unsafe extern "system" fn(isize, u32, usize, u32)>,
      ) -> usize;
      fn KillTimer(hwnd: isize, id: usize) -> i32;
      fn InvalidateRect(hwnd: isize, rect: *const c_void, erase: i32) -> i32;
      fn BeginPaint(hwnd: isize, paint: *mut Paint) -> isize;
      fn EndPaint(hwnd: isize, paint: *const Paint) -> i32;
      fn FillRect(hdc: isize, rect: *const Rect, brush: isize) -> i32;
      fn DrawTextW(hdc: isize, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
      fn GetForegroundWindow() -> isize;
      fn SetForegroundWindow(hwnd: isize) -> i32;
      fn SetFocus(hwnd: isize) -> isize;
      fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
      fn AttachThreadInput(attach: u32, to: u32, on: i32) -> i32;
      fn GetKeyState(key: i32) -> i16;
      fn GetDpiForWindow(hwnd: isize) -> u32;
      fn LoadCursorW(instance: isize, name: *const u16) -> isize;
   }

   #[link(name = "gdi32")]
   unsafe extern "system" {
      fn CreateSolidBrush(color: u32) -> isize;
      fn CreatePen(style: i32, width: i32, color: u32) -> isize;
      fn DeleteObject(object: isize) -> i32;
      fn SelectObject(hdc: isize, object: isize) -> isize;
      fn GetStockObject(which: i32) -> isize;
      fn Ellipse(hdc: isize, left: i32, top: i32, right: i32, bottom: i32) -> i32;
      fn Arc(
         hdc: isize,
         left: i32,
         top: i32,
         right: i32,
         bottom: i32,
         x_start: i32,
         y_start: i32,
         x_end: i32,
         y_end: i32,
      ) -> i32;
      fn RoundRect(
         hdc: isize,
         left: i32,
         top: i32,
         right: i32,
         bottom: i32,
         width: i32,
         height: i32,
      ) -> i32;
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
      fn GetCurrentThreadId() -> u32;
      fn GetModuleHandleW(name: *const u16) -> *mut c_void;
   }

   enum Command {
      AddKey {
         id:    u64,
         keys:  (u32, u32),
         reply: mpsc::Sender<bool>,
      },
      RemoveKey(u64),
      ShowCover {
         id:    u64,
         look:  CoverLook,
         reply: mpsc::Sender<bool>,
      },
      CloseCover(u64),
   }

   struct Worker {
      thread: u32,
      send:   Mutex<mpsc::Sender<Command>>,
   }

   struct CoverWindow {
      id:     u64,
      hwnd:   isize,
      owner:  isize,
      placed: Rect,
      angle:  f32,
      look:   CoverLook,
      typed:  Vec<u16>,
   }

   thread_local! {
      static KEYS: RefCell<Vec<(i32, u64)>> = const { RefCell::new(Vec::new()) };
      static NEXT_KEY: RefCell<i32> = const { RefCell::new(FIRST_HOTKEY) };
      static COVERS: RefCell<Vec<CoverWindow>> = const { RefCell::new(Vec::new()) };
      static CLASS: RefCell<bool> = const { RefCell::new(false) };
   }

   static WORKER: OnceLock<Option<Worker>> = OnceLock::new();
   static STREAMS: Mutex<Vec<(u64, Option<String>, std::process::Child)>> = Mutex::new(Vec::new());

   fn wide(text: &str) -> Vec<u16> {
      text.encode_utf16().chain(std::iter::once(0)).collect()
   }

   const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
      (blue as u32) << 16 | (green as u32) << 8 | red as u32
   }

   fn worker() -> Option<&'static Worker> {
      WORKER
         .get_or_init(|| {
            let (ready_tx, ready_rx) = mpsc::channel::<u32>();
            let (send, receive) = mpsc::channel::<Command>();
            let spawned = std::thread::Builder::new()
               .name("velacord-desk".to_owned())
               .spawn(move || run(&ready_tx, &receive));
            if let Err(err) = spawned {
               log::warn!("desk: no thread: {err}");
               return None;
            }
            let thread = ready_rx.recv_timeout(Duration::from_secs(5)).ok()?;
            Some(Worker {
               thread,
               send: Mutex::new(send),
            })
         })
         .as_ref()
   }

   fn post(command: Command) -> bool {
      let Some(worker) = worker() else {
         return false;
      };
      let sent = worker
         .send
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .send(command)
         .is_ok();
      sent && unsafe { PostThreadMessageW(worker.thread, WM_APP, 0, 0) } != 0
   }

   fn run(ready: &mpsc::Sender<u32>, commands: &mpsc::Receiver<Command>) {
      let mut msg = Msg {
         hwnd:    0,
         message: 0,
         wparam:  0,
         lparam:  0,
         time:    0,
         pt:      [0; 2],
         private: 0,
      };
      unsafe { PeekMessageW(&raw mut msg, 0, WM_USER, WM_USER, PM_NOREMOVE) };
      if ready.send(unsafe { GetCurrentThreadId() }).is_err() {
         return;
      }
      loop {
         let got = unsafe { GetMessageW(&raw mut msg, 0, 0, 0) };
         if got <= 0 {
            return;
         }
         if msg.hwnd == 0 && msg.message == WM_APP {
            while let Ok(command) = commands.try_recv() {
               handle(command);
            }
            continue;
         }
         if msg.hwnd == 0 && msg.message == WM_HOTKEY {
            let hotkey = i32::try_from(msg.wparam).unwrap_or(-1);
            let id = KEYS.with_borrow(|keys| {
               keys
                  .iter()
                  .find(|(key, _)| *key == hotkey)
                  .map(|(_, id)| *id)
            });
            if let Some(id) = id {
               phoenix_runtime::wasm_button_pressed(id);
            }
            continue;
         }
         unsafe {
            TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
         }
      }
   }

   fn handle(command: Command) {
      match command {
         Command::AddKey { id, keys, reply } => {
            let _ = reply.send(add_key(id, keys));
         },
         Command::RemoveKey(id) => {
            let held = KEYS.with_borrow_mut(|keys| {
               let at = keys.iter().position(|(_, held)| *held == id)?;
               Some(keys.remove(at).0)
            });
            if let Some(hotkey) = held {
               unsafe { UnregisterHotKey(0, hotkey) };
            }
         },
         Command::ShowCover { id, look, reply } => {
            let _ = reply.send(show_cover(id, look));
         },
         Command::CloseCover(id) => {
            let hwnd = COVERS.with_borrow(|covers| {
               covers
                  .iter()
                  .find(|cover| cover.id == id)
                  .map(|cover| cover.hwnd)
            });
            if let Some(hwnd) = hwnd {
               unsafe { DestroyWindow(hwnd) };
            }
         },
      }
   }

   fn add_key(id: u64, (modifiers, vk): (u32, u32)) -> bool {
      let used = KEYS.with_borrow(|keys| keys.iter().map(|(key, _)| *key).collect::<Vec<_>>());
      let hotkey = NEXT_KEY.with_borrow_mut(|next| {
         for _ in FIRST_HOTKEY..=LAST_HOTKEY {
            let candidate = *next;
            *next = if candidate >= LAST_HOTKEY {
               FIRST_HOTKEY
            } else {
               candidate + 1
            };
            if !used.contains(&candidate) {
               return Some(candidate);
            }
         }
         None
      });
      let Some(hotkey) = hotkey else {
         return false;
      };
      if unsafe { RegisterHotKey(0, hotkey, modifiers | MOD_NOREPEAT, vk) } == 0 {
         return false;
      }
      KEYS.with_borrow_mut(|keys| keys.push((hotkey, id)));
      true
   }

   fn virtual_key(key: &str) -> Option<u32> {
      let key = key.to_ascii_lowercase();
      if let [byte] = key.as_bytes()
         && (byte.is_ascii_lowercase() || byte.is_ascii_digit())
      {
         return Some(u32::from(byte.to_ascii_uppercase()));
      }
      if ShortcutSpec::is_function_key(&key) {
         let number = key[1..].parse::<u32>().ok()?;
         return Some(0x70 + number - 1);
      }
      Some(match key.as_str() {
         "space" => 0x20,
         "enter" | "return" => 0x0D,
         "tab" => 0x09,
         "escape" | "esc" => 0x1B,
         "backspace" => 0x08,
         "delete" | "del" => 0x2E,
         "insert" | "ins" => 0x2D,
         "home" => 0x24,
         "end" => 0x23,
         "pageup" => 0x21,
         "pagedown" => 0x22,
         "up" => 0x26,
         "down" => 0x28,
         "left" => 0x25,
         "right" => 0x27,
         "plus" | "=" => 0xBB,
         "minus" | "-" => 0xBD,
         "," => 0xBC,
         "." => 0xBE,
         _ => return None,
      })
   }

   pub fn add_global_shortcut(id: u64, shortcut: &ShortcutSpec) -> Result<(), Denied> {
      let vk = virtual_key(&shortcut.key).ok_or(Denied::Failed)?;
      let mut modifiers = 0;
      if shortcut.ctrl {
         modifiers |= MOD_CONTROL;
      }
      if shortcut.alt {
         modifiers |= MOD_ALT;
      }
      if shortcut.shift {
         modifiers |= MOD_SHIFT;
      }
      let (reply, answer) = mpsc::channel();
      if !post(Command::AddKey {
         id,
         keys: (modifiers, vk),
         reply,
      }) {
         return Err(Denied::Failed);
      }
      match answer.recv_timeout(Duration::from_secs(2)) {
         Ok(true) => Ok(()),
         _ => {
            post(Command::RemoveKey(id));
            Err(Denied::Failed)
         },
      }
   }

   pub fn remove_global_shortcut(id: u64) {
      if WORKER.get().is_some() {
         post(Command::RemoveKey(id));
      }
   }

   pub fn show(id: u64, look: CoverLook) -> Result<(), Denied> {
      let (reply, answer) = mpsc::channel();
      if !post(Command::ShowCover { id, look, reply }) {
         return Err(Denied::Failed);
      }
      match answer.recv_timeout(Duration::from_secs(2)) {
         Ok(true) => Ok(()),
         _ => {
            post(Command::CloseCover(id));
            Err(Denied::Failed)
         },
      }
   }

   pub fn close(id: u64) {
      if WORKER.get().is_some() {
         post(Command::CloseCover(id));
      }
   }

   fn card_helper() -> Option<std::path::PathBuf> {
      let dll = crate::managed::loaded_path().ok()?;
      let dir = dll.parent()?;
      ["velacord.exe", "phoenix-inject.exe"]
         .into_iter()
         .map(|name| dir.join(name))
         .find(|path| path.is_file())
   }

   fn open_card(text: &str) -> Option<(std::process::Child, isize)> {
      use std::{
         io::BufRead as _,
         os::windows::process::CommandExt as _,
         process::{
            Command,
            Stdio,
         },
      };
      const CREATE_NO_WINDOW: u32 = 0x0800_0000;
      let Some(helper) = card_helper() else {
         log::warn!("go live: no helper next to phoenix.dll for the text card");
         return None;
      };
      let mut child = Command::new(&helper)
         .arg("--stream-card")
         .arg(text)
         .stdin(Stdio::piped())
         .stdout(Stdio::piped())
         .stderr(Stdio::null())
         .creation_flags(CREATE_NO_WINDOW)
         .spawn()
         .inspect_err(|err| log::warn!("go live: text card helper did not start: {err}"))
         .ok()?;
      let stdout = child.stdout.take()?;
      let (reply, answer) = mpsc::channel();
      std::thread::spawn(move || {
         let mut line = String::new();
         let _ = std::io::BufReader::new(stdout).read_line(&mut line);
         let _ = reply.send(line.trim().parse::<usize>().ok());
      });
      match answer.recv_timeout(Duration::from_secs(5)) {
         Ok(Some(hwnd)) if hwnd != 0 => Some((child, hwnd.cast_signed())),
         _ => {
            let _ = child.kill();
            let _ = child.wait();
            None
         },
      }
   }

   pub fn stream_text(id: u64, text: String) -> Result<(), StreamRefusal> {
      if !crate::go_live::ready() {
         return Err(StreamRefusal::Unavailable);
      }
      let Some((mut child, hwnd)) = open_card(&text) else {
         return Err(StreamRefusal::NoWindow);
      };
      if let Err(refused) = crate::go_live::start(&format!("window:{}", hwnd.cast_unsigned())) {
         let _ = child.kill();
         let _ = child.wait();
         return Err(refused);
      }
      STREAMS
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .push((id, None, child));
      Ok(())
   }

   pub fn set_stream_key(id: u64, key: String) {
      let mut streams = STREAMS.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some((_, held, _)) = streams.iter_mut().find(|(stream, ..)| *stream == id) {
         *held = Some(key);
      }
   }

   pub fn end_text_stream(id: u64) {
      let ended = {
         let mut streams = STREAMS.lock().unwrap_or_else(PoisonError::into_inner);
         streams
            .iter()
            .position(|(stream, ..)| *stream == id)
            .map(|at| streams.remove(at))
      };
      if let Some((_, key, mut child)) = ended {
         if let Some(key) = key {
            crate::go_live::stop(&key);
         }
         let _ = child.kill();
         let _ = child.wait();
      }
   }

   fn register_class() -> bool {
      if CLASS.with_borrow(|made| *made) {
         return true;
      }
      let name = wide("VelacordCover");
      let class = WndClass {
         size:       u32::try_from(size_of::<WndClass>()).unwrap_or(0),
         style:      0,
         proc:       cover_proc,
         cls_extra:  0,
         wnd_extra:  0,
         instance:   unsafe { GetModuleHandleW(ptr::null()) }
            .addr()
            .cast_signed(),
         icon:       0,
         cursor:     unsafe { LoadCursorW(0, IDC_ARROW as *const u16) },
         background: 0,
         menu_name:  ptr::null(),
         class_name: name.as_ptr(),
         icon_small: 0,
      };
      let made = unsafe { RegisterClassExW(&raw const class) } != 0;
      CLASS.with_borrow_mut(|done| *done = made);
      made
   }

   fn owner_rect(owner: isize) -> Option<Rect> {
      let mut rect = Rect::default();
      (unsafe { GetWindowRect(owner, (&raw mut rect).cast::<[i32; 4]>()) } != 0
         && rect.right > rect.left
         && rect.bottom > rect.top)
         .then_some(rect)
   }

   fn show_cover(id: u64, look: CoverLook) -> bool {
      let Some(owner) = crate::system::main_window() else {
         return false;
      };
      if !register_class() {
         return false;
      }
      let Some(rect) = owner_rect(owner) else {
         return false;
      };
      let class = wide("VelacordCover");
      let title = wide("Discord");
      let hwnd = unsafe {
         CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            owner,
            0,
            GetModuleHandleW(ptr::null()),
            ptr::null(),
         )
      };
      if hwnd == 0 {
         return false;
      }
      COVERS.with_borrow_mut(|covers| {
         covers.push(CoverWindow {
            id,
            hwnd,
            owner,
            placed: rect,
            angle: 0.0,
            look,
            typed: Vec::new(),
         });
      });
      unsafe {
         SetTimer(hwnd, TIMER_ID, TICK_MS, None);
         ShowWindow(hwnd, SW_SHOWNA);
      }
      if unsafe { GetForegroundWindow() } == owner {
         focus(hwnd, owner);
      }
      true
   }

   fn focus(hwnd: isize, owner: isize) {
      unsafe {
         let theirs = GetWindowThreadProcessId(owner, ptr::null_mut());
         let ours = GetCurrentThreadId();
         let attached = theirs != 0 && theirs != ours && AttachThreadInput(ours, theirs, 1) != 0;
         SetForegroundWindow(hwnd);
         SetFocus(hwnd);
         if attached {
            AttachThreadInput(ours, theirs, 0);
         }
      }
   }

   fn tick(hwnd: isize) {
      let follow = COVERS.with_borrow_mut(|covers| {
         let cover = covers.iter_mut().find(|cover| cover.hwnd == hwnd)?;
         cover.angle = (cover.angle - 12.0).rem_euclid(360.0);
         if unsafe { IsWindow(cover.owner) } == 0 {
            return Some(None);
         }
         let rect = owner_rect(cover.owner)?;
         if rect == cover.placed {
            return None;
         }
         cover.placed = rect;
         Some(Some(rect))
      });
      match follow {
         Some(None) => {
            unsafe { DestroyWindow(hwnd) };
            return;
         },
         Some(Some(rect)) => unsafe {
            SetWindowPos(
               hwnd,
               0,
               rect.left,
               rect.top,
               rect.right - rect.left,
               rect.bottom - rect.top,
               SWP_NOZORDER | SWP_NOACTIVATE,
            );
         },
         None => {},
      }
      unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
   }

   fn typed(hwnd: isize, unit: u16) {
      let ctrl = unsafe { GetKeyState(VK_CONTROL) } < 0;
      let alt = unsafe { GetKeyState(VK_MENU) } < 0;
      let submit = COVERS.with_borrow_mut(|covers| {
         let cover = covers.iter_mut().find(|cover| cover.hwnd == hwnd)?;
         match unit {
            0x0D => {
               Some((
                  cover.id,
                  String::from_utf16_lossy(&std::mem::take(&mut cover.typed)),
               ))
            },
            0x08 => {
               cover.typed.pop();
               None
            },
            unit if unit >= 0x20 && unit != 0x7F && !ctrl && !alt => {
               if cover.typed.len() < MOST_TYPED {
                  cover.typed.push(unit);
               }
               None
            },
            _ => None,
         }
      });
      if let Some((id, text)) = submit {
         phoenix_runtime::wasm_submitted(id, text);
      }
   }

   struct Gdi(isize);

   impl Drop for Gdi {
      fn drop(&mut self) {
         if self.0 != 0 {
            unsafe { DeleteObject(self.0) };
         }
      }
   }

   fn font(px: f32, weight: i32) -> Gdi {
      let face = wide("Segoe UI");
      #[expect(clippy::cast_possible_truncation, reason = "font sizes are small")]
      let height = -(px.round() as i32);
      Gdi(unsafe {
         CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            face.as_ptr(),
         )
      })
   }

   fn text_at(hdc: isize, text: &str, rect: &mut Rect, format: u32) {
      let wide = text.encode_utf16().collect::<Vec<_>>();
      let count = i32::try_from(wide.len()).unwrap_or(i32::MAX);
      unsafe { DrawTextW(hdc, wide.as_ptr(), count, rect, format | DT_NOPREFIX) };
   }

   #[expect(
      clippy::cast_possible_truncation,
      reason = "pixel math on window sizes"
   )]
   fn paint_into(hdc: isize, size: Rect, scale: f32, angle: f32, look: &CoverLook) {
      let px = |value: f32| (value * scale).round() as i32;
      let background = Gdi(unsafe { CreateSolidBrush(rgb(0x31, 0x33, 0x38)) });
      unsafe {
         FillRect(hdc, &raw const size, background.0);
         SetBkMode(hdc, TRANSPARENT);
      }
      let width = size.right - size.left;
      let height = size.bottom - size.top;
      let center_x = width / 2;
      match look {
         CoverLook::Loading { title, detail } => {
            let spinner = px(48.0);
            let gap = px(18.0);
            let title_font = font(16.0 * scale, 400);
            let detail_font = font(14.0 * scale, 400);
            let title_height = px(22.0);
            let detail_height = px(20.0);
            let total = spinner + gap + title_height + gap + detail_height;
            let top = (height - total) / 2;
            let border = px(5.0).max(1);
            let inset = border / 2;
            let (left, upper) = (center_x - spinner / 2 + inset, top + inset);
            let (right, lower) = (center_x + spinner / 2 - inset, top + spinner - inset);
            let track = Gdi(unsafe { CreatePen(0, border, rgb(0x4e, 0x50, 0x58)) });
            let lit = Gdi(unsafe { CreatePen(0, border, rgb(0x58, 0x65, 0xf2)) });
            unsafe {
               let brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
               let pen = SelectObject(hdc, track.0);
               Ellipse(hdc, left, upper, right, lower);
               SelectObject(hdc, lit.0);
               let middle = ((left + right) / 2, (upper + lower) / 2);
               let reach = spinner as f32;
               let point = |degrees: f32| {
                  let radians = degrees.to_radians();
                  (
                     middle.0 + (radians.cos() * reach) as i32,
                     middle.1 - (radians.sin() * reach) as i32,
                  )
               };
               let start = point(angle + 45.0);
               let end = point(angle + 135.0);
               Arc(
                  hdc, left, upper, right, lower, start.0, start.1, end.0, end.1,
               );
               SelectObject(hdc, pen);
               SelectObject(hdc, brush);
            }
            unsafe { SetTextColor(hdc, rgb(0xdb, 0xde, 0xe1)) };
            let previous = unsafe { SelectObject(hdc, title_font.0) };
            let mut line = Rect {
               left:   0,
               top:    top + spinner + gap,
               right:  width,
               bottom: top + spinner + gap + title_height,
            };
            text_at(
               hdc,
               title,
               &mut line,
               DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            unsafe {
               SelectObject(hdc, detail_font.0);
               SetTextColor(hdc, rgb(0x94, 0x9b, 0xa4));
            }
            let mut small = Rect {
               left:   0,
               top:    line.bottom + gap,
               right:  width,
               bottom: line.bottom + gap + detail_height,
            };
            text_at(
               hdc,
               detail,
               &mut small,
               DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            unsafe { SelectObject(hdc, previous) };
         },
         CoverLook::Text(text) => {
            let body = font(16.0 * scale, 400);
            let previous = unsafe { SelectObject(hdc, body.0) };
            let (pad_x, pad_y) = (px(20.0), px(16.0));
            let most = px(520.0).min(width - px(40.0)).max(px(120.0));
            let mut measure = Rect {
               left:   0,
               top:    0,
               right:  most - 2 * pad_x,
               bottom: 0,
            };
            text_at(
               hdc,
               text,
               &mut measure,
               DT_CENTER | DT_WORDBREAK | DT_CALCRECT,
            );
            let inner_w = (measure.right - measure.left).min(most - 2 * pad_x);
            let inner_h = measure.bottom - measure.top;
            let box_w = inner_w + 2 * pad_x;
            let box_h = inner_h + 2 * pad_y;
            let left = center_x - box_w / 2;
            let top = (height - box_h) / 2;
            let fill = Gdi(unsafe { CreateSolidBrush(rgb(0x2b, 0x2d, 0x31)) });
            let edge = Gdi(unsafe { CreatePen(0, 1, rgb(0x2b, 0x2d, 0x31)) });
            unsafe {
               let brush = SelectObject(hdc, fill.0);
               let pen = SelectObject(hdc, edge.0);
               let round = px(16.0);
               RoundRect(hdc, left, top, left + box_w, top + box_h, round, round);
               SelectObject(hdc, pen);
               SelectObject(hdc, brush);
               SetTextColor(hdc, rgb(0xdb, 0xde, 0xe1));
            }
            let mut inside = Rect {
               left:   left + pad_x,
               top:    top + pad_y,
               right:  left + pad_x + inner_w,
               bottom: top + pad_y + inner_h,
            };
            text_at(hdc, text, &mut inside, DT_CENTER | DT_WORDBREAK);
            unsafe { SelectObject(hdc, previous) };
         },
      }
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
      let state = COVERS.with_borrow(|covers| {
         let cover = covers.iter().find(|cover| cover.hwnd == hwnd)?;
         Some((cover.angle, cover.look.clone(), cover.owner))
      });
      if let Some((angle, look, owner)) = state
         && size.right > 0
         && size.bottom > 0
      {
         #[expect(clippy::cast_precision_loss, reason = "dpi is a small number")]
         let scale = (unsafe { GetDpiForWindow(owner) }.max(96) as f32) / 96.0;
         unsafe {
            let memory = CreateCompatibleDC(hdc);
            let bitmap = CreateCompatibleBitmap(hdc, size.right, size.bottom);
            if memory != 0 && bitmap != 0 {
               let old = SelectObject(memory, bitmap);
               paint_into(memory, size, scale, angle, &look);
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

   unsafe extern "system" fn cover_proc(
      hwnd: isize,
      message: u32,
      wparam: usize,
      lparam: isize,
   ) -> isize {
      let handled = panic::catch_unwind(AssertUnwindSafe(|| {
         match message {
            WM_PAINT => {
               paint(hwnd);
               Some(0)
            },
            WM_ERASEBKGND => Some(1),
            WM_TIMER if wparam == TIMER_ID => {
               tick(hwnd);
               Some(0)
            },
            WM_CHAR => {
               typed(hwnd, u16::try_from(wparam).unwrap_or(0));
               Some(0)
            },
            WM_CLOSE => Some(0),
            WM_DESTROY => {
               unsafe { KillTimer(hwnd, TIMER_ID) };
               COVERS.with_borrow_mut(|covers| covers.retain(|cover| cover.hwnd != hwnd));
               Some(0)
            },
            _ => None,
         }
      }));
      match handled {
         Ok(Some(result)) => result,
         Ok(None) => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
         Err(_) => 0,
      }
   }
}

#[cfg(windows)]
pub fn add_global_shortcut(id: u64, shortcut: &ShortcutSpec) -> Result<(), Denied> {
   windows::add_global_shortcut(id, shortcut)
}

#[cfg(windows)]
pub fn remove_global_shortcut(id: u64) {
   windows::remove_global_shortcut(id);
}

#[cfg(windows)]
pub fn show_cover(id: u64, look: CoverLook) -> Result<(), Denied> {
   windows::show(id, look)
}

#[cfg(windows)]
pub fn close_cover(id: u64) {
   windows::close(id);
}

#[cfg(windows)]
pub fn stream_text(id: u64, text: String) -> Result<(), StreamRefusal> {
   windows::stream_text(id, text)
}

#[cfg(windows)]
pub fn set_stream_key(id: u64, key: String) {
   windows::set_stream_key(id, key);
}

#[cfg(windows)]
pub fn end_text_stream(id: u64) {
   windows::end_text_stream(id);
}

#[cfg(not(windows))]
pub fn stream_text(_id: u64, _text: String) -> Result<(), StreamRefusal> {
   Err(StreamRefusal::Unavailable)
}

#[cfg(not(windows))]
pub fn set_stream_key(_id: u64, _key: String) {}

#[cfg(not(windows))]
pub const fn end_text_stream(_id: u64) {}

#[cfg(not(windows))]
pub const fn add_global_shortcut(_id: u64, _shortcut: &ShortcutSpec) -> Result<(), Denied> {
   Err(Denied::NotOnThisPlatform)
}

#[cfg(not(windows))]
pub const fn remove_global_shortcut(_id: u64) {}

#[cfg(not(windows))]
pub fn show_cover(_id: u64, _look: CoverLook) -> Result<(), Denied> {
   Err(Denied::NotOnThisPlatform)
}

#[cfg(not(windows))]
pub const fn close_cover(_id: u64) {}
