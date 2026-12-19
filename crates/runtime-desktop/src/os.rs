use phoenix_hook::image::Image;

pub trait DesktopOs {
   fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>);

   fn force_redraw(validation_offset: usize);

   fn request_frames() {
      Self::force_redraw(0);
   }

   #[cfg_attr(
      not(all(x86_desktop, target_os = "linux")),
      expect(dead_code, reason = "only x86 Linux frames chain on Wayland")
   )]
   fn frame_again() {}

   #[cfg_attr(
      not(any(x86_desktop, target_os = "macos", windows)),
      expect(dead_code, reason = "phoenix.native.hook, its one reader, has no arm64 Linux stub")
   )]
   fn current_thread_id() -> u32;

   fn image_base(image: &Image<'_>) -> usize;

   fn read_memory(addr: usize, len: usize) -> Option<Vec<u8>>;

   fn system() -> String;

   fn primary_held() -> Option<bool>;

   fn tap_modifiers() -> phoenix_runtime::TapModifiers;

   fn hung() -> bool {
      false
   }
}

#[cfg(target_os = "linux")] pub use linux::Linux as Os;
#[cfg(target_os = "macos")] pub use macos::Macos as Os;
#[cfg(windows)] pub use windows::FORCE_UPDATE_MESSAGE;
#[cfg(windows)] pub use windows::Windows as Os;

#[cfg(windows)]
mod windows {
   use std::{
      ffi::c_void,
      sync::atomic::{
         AtomicU32,
         Ordering,
      },
   };

   use phoenix_hook::{
      image::Image,
      x86,
   };

   use super::DesktopOs;

   pub static FORCE_UPDATE_MESSAGE: AtomicU32 = AtomicU32::new(0x0405);
   const GWLP_USERDATA: i32 = -21;

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetCurrentThreadId() -> u32;
   }

   #[link(name = "user32")]
   unsafe extern "system" {
      fn EnumWindows(cb: unsafe extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
      fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
      fn IsWindowVisible(hwnd: isize) -> i32;
      fn GetClassNameW(hwnd: isize, buf: *mut u16, max_count: i32) -> i32;
      fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
      fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
      fn InvalidateRect(hwnd: isize, rect: *const c_void, erase: i32) -> i32;
      fn IsHungAppWindow(hwnd: isize) -> i32;
      fn IsIconic(hwnd: isize) -> i32;
   }

   #[repr(C)]
   struct OsVersionInfo {
      size:     u32,
      major:    u32,
      minor:    u32,
      build:    u32,
      platform: u32,
      service:  [u16; 128],
   }

   #[link(name = "ntdll")]
   unsafe extern "system" {
      fn RtlGetVersion(info: *mut OsVersionInfo) -> i32;
   }

   #[link(name = "user32")]
   unsafe extern "system" {
      fn GetAsyncKeyState(key: i32) -> i16;
      fn GetKeyState(key: i32) -> i16;
      fn GetSystemMetrics(index: i32) -> i32;
   }

   pub struct Windows;

   impl DesktopOs for Windows {
      fn tap_modifiers() -> phoenix_runtime::TapModifiers {
         let (ctrl, shift) = unsafe { (GetKeyState(0x11) < 0, GetKeyState(0x10) < 0) };
         phoenix_runtime::TapModifiers { ctrl, shift }
      }

      fn install(_image: &Image<'static>, _ix: &crate::located::LazyIndex<'_>) {}

      fn force_redraw(validation_offset: usize) {
         let target = (std::process::id(), validation_offset);
         unsafe { EnumWindows(redraw_zed_window, (&raw const target).addr().cast_signed()) };
      }

      fn current_thread_id() -> u32 {
         unsafe { GetCurrentThreadId() }
      }

      fn image_base(image: &Image<'_>) -> usize {
         image.pdata.map_or(0, |pdata| pdata.image_base)
      }

      fn read_memory(addr: usize, len: usize) -> Option<Vec<u8>> {
         x86::read_memory(addr, len)
      }

      fn system() -> String {
         let mut info = OsVersionInfo {
            size:     u32::try_from(size_of::<OsVersionInfo>()).unwrap_or_default(),
            major:    0,
            minor:    0,
            build:    0,
            platform: 0,
            service:  [0; 128],
         };
         unsafe { RtlGetVersion(&raw mut info) };
         format!("Windows {}.{}.{}", info.major, info.minor, info.build)
      }

      fn primary_held() -> Option<bool> {
         const SM_SWAPBUTTON: i32 = 23;
         let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
         let state = unsafe { GetAsyncKeyState(if swapped { 0x02 } else { 0x01 }) };
         Some(state < 0)
      }

      fn hung() -> bool {
         let mut found = (std::process::id(), false);
         unsafe { EnumWindows(hung_window, (&raw mut found).addr().cast_signed()) };
         found.1
      }
   }

   unsafe extern "system" fn hung_window(hwnd: isize, lparam: isize) -> i32 {
      let found = unsafe { &mut *(lparam as *mut (u32, bool)) };
      let mut pid = 0u32;
      let hung = unsafe {
         GetWindowThreadProcessId(hwnd, &raw mut pid);
         pid == found.0 && IsWindowVisible(hwnd) != 0 && IsHungAppWindow(hwnd) != 0
      };
      found.1 |= hung;
      i32::from(!hung)
   }

   unsafe extern "system" fn redraw_zed_window(hwnd: isize, lparam: isize) -> i32 {
      let (want_pid, val_off) = unsafe { *(lparam as *const (u32, usize)) };
      let mut pid = 0u32;
      unsafe {
         GetWindowThreadProcessId(hwnd, &raw mut pid);
         if pid != want_pid || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
         }
         if val_off != 0 {
            let mut cls = [0u16; 32];
            let n = GetClassNameW(hwnd, cls.as_mut_ptr(), 32).cast_unsigned() as usize;
            if cls
               .get(..n)
               .is_some_and(|name| name.iter().copied().eq("Zed::Window".encode_utf16()))
            {
               let user_data = GetWindowLongPtrW(hwnd, GWLP_USERDATA).cast_unsigned();
               let word = |at: usize| {
                  x86::read_memory(at, 8)
                     .and_then(|bytes| bytes.try_into().ok())
                     .map(usize::from_le_bytes)
               };
               let pointer =
                  |at: usize| word(at).filter(|&value| value != 0 && value != usize::MAX);
               if let Some(rc) = pointer(user_data)
                  && pointer(rc).is_some()
                  && let Some(validation) = rc.checked_add(val_off).and_then(word)
               {
                  PostMessageW(
                     hwnd,
                     FORCE_UPDATE_MESSAGE.load(Ordering::Acquire),
                     validation,
                     0,
                  );
                  return 1;
               }
            }
         }
         InvalidateRect(hwnd, std::ptr::null(), 0);
      }
      1
   }
}

#[cfg(target_os = "linux")]
mod linux {
   use std::{
      cell::Cell,
      ffi::{
         CStr,
         c_char,
         c_void,
      },
      ptr::NonNull,
      sync::{
         Mutex,
         OnceLock,
         PoisonError,
         atomic::{
            AtomicPtr,
            AtomicU8,
            AtomicU64,
            AtomicUsize,
            Ordering,
         },
      },
      time::Instant,
   };

   use phoenix_hook::{
      Inline,
      image::Image,
      x86,
   };

   use super::DesktopOs;

   type FrameFn = unsafe fn(*const usize, usize, usize, usize) -> usize;
   type PingFn = unsafe fn(*const usize);

   struct Frame {
      orig:         FrameFn,
      force_render: usize,
      ping:         PingFn,
   }

   #[derive(Clone, Copy, PartialEq, Eq)]
   struct Window {
      status:    usize,
      ping:      usize,
      requested: usize,
   }

   const IDLE: u8 = 7;
   const REQUESTED: u8 = 5;
   const IN_FLIGHT: u8 = 1;
   const AGAIN: u8 = 2;
   const RC_VALUE: usize = 0x10;
   const FORCE_MS: u64 = 100;

   static FRAME: OnceLock<Frame> = OnceLock::new();
   static WINDOWS: Mutex<Vec<Window>> = Mutex::new(Vec::new());
   static EPOCH: OnceLock<Instant> = OnceLock::new();
   static FORCE_UNTIL: AtomicU64 = AtomicU64::new(0);

   thread_local! {
      static AGAIN_WANTED: Cell<bool> = const { Cell::new(false) };
   }

   fn now_ms() -> u64 {
      u64::try_from(EPOCH.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
   }

   unsafe fn frame_detour(window: *const usize, requested: usize, b: usize, c: usize) -> usize {
      let Some(frame) = FRAME.get() else {
         return 0;
      };
      let [state, _, status, ping, requested_cell] =
         unsafe { std::ptr::read(window.cast::<[usize; 5]>()) };
      if now_ms() < FORCE_UNTIL.load(Ordering::Acquire) {
         unsafe { *((state + frame.force_render) as *mut u8) = 1 };
      }
      remember(Window {
         status,
         ping,
         requested: requested_cell,
      });
      let outer = AGAIN_WANTED.replace(false);
      let result = unsafe { (frame.orig)(window, requested, b, c) };
      if AGAIN_WANTED.replace(outer) {
         let status = unsafe { AtomicU8::from_ptr((status + RC_VALUE) as *mut u8) };
         let _ = status.compare_exchange(IN_FLIGHT, AGAIN, Ordering::AcqRel, Ordering::Acquire);
      }
      result
   }

   fn remember(window: Window) {
      let mut windows = WINDOWS.lock().unwrap_or_else(PoisonError::into_inner);
      if windows.contains(&window) {
         return;
      }
      for counted in [window.status, window.ping, window.requested] {
         unsafe { AtomicU64::from_ptr(counted as *mut u64).fetch_add(1, Ordering::Relaxed) };
      }
      windows.push(window);
   }

   fn request_frame(frame: &Frame, window: Window) {
      let status = unsafe { AtomicU8::from_ptr((window.status + RC_VALUE) as *mut u8) };
      if status
         .compare_exchange(IDLE, REQUESTED, Ordering::AcqRel, Ordering::Acquire)
         .is_err()
      {
         let _ = status.compare_exchange(IN_FLIGHT, AGAIN, Ordering::AcqRel, Ordering::Acquire);
         return;
      }
      let mut now = libc::timespec {
         tv_sec:  0,
         tv_nsec: 0,
      };
      unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now) };
      let requested = window.requested + RC_VALUE;
      unsafe {
         *(requested as *mut i64) = now.tv_sec;
         *((requested + 8) as *mut u32) = u32::try_from(now.tv_nsec).unwrap_or(0);
      }
      let ping = window.ping;
      unsafe { (frame.ping)(&raw const ping) };
   }

   fn skip_va_scaler(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let skip = crate::located::get("locate::video::va_scaler", || {
         phoenix_sigs::locate::video::va_scaler(ix)
      });
      let skip = match skip {
         Ok(skip) => skip,
         Err(err) => {
            log::warn!("desktop video: {err}, clips keep vapostproc");
            return;
         },
      };
      match unsafe { image.write_code(skip.site, &skip.patched[..skip.len]) } {
         Ok(()) => log::info!("desktop video: skipping vapostproc @ {:#x}", skip.site),
         Err(err) => log::warn!("desktop video: {err}"),
      }
   }

   #[cfg(target_arch = "x86_64")]
   fn check_http_video_source(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let patch = match crate::located::get("locate::http_source_check", || {
         phoenix_sigs::locate::video::http_source_check(ix)
      }) {
         Ok(patch) => patch,
         Err(err) => {
            log::warn!("desktop video: {err}, HTTP video keeps downloading before playback");
            return;
         },
      };
      if patch.shipped == patch.patched {
         log::info!("desktop video: Discord already looks for an HTTP source");
         return;
      }
      if !supports_video_tls() {
         log::warn!("desktop video: no GIO TLS backend, HTTPS video keeps downloading before playback");
         return;
      }
      match unsafe { image.write_code(patch.site, &patch.patched[..patch.len]) } {
         Ok(()) => log::info!("desktop video: enabled HTTP source detection"),
         Err(err) => log::warn!("desktop video: {err}"),
      }
   }

   #[cfg(target_arch = "x86_64")]
   fn supports_video_tls() -> bool {
      type DefaultBackend = unsafe extern "C" fn() -> *mut c_void;
      type SupportsTls = unsafe extern "C" fn(*mut c_void) -> libc::c_int;

      unsafe {
         let gio = libc::dlopen(c"libgio-2.0.so.0".as_ptr(), libc::RTLD_NOW);
         if gio.is_null() {
            return false;
         }
         let default = libc::dlsym(gio, c"g_tls_backend_get_default".as_ptr());
         let supports = libc::dlsym(gio, c"g_tls_backend_supports_tls".as_ptr());
         if default.is_null() || supports.is_null() {
            return false;
         }
         let default = std::mem::transmute::<*mut c_void, DefaultBackend>(default);
         let supports = std::mem::transmute::<*mut c_void, SupportsTls>(supports);
         let backend = default();
         !backend.is_null() && supports(backend) != 0
      }
   }

   #[repr(C)]
   struct Str {
      ptr: *const u8,
      len: usize,
   }

   impl Str {
      unsafe fn is(&self, text: &[u8]) -> bool {
         self.len == text.len() && unsafe { std::slice::from_raw_parts(self.ptr, self.len) } == text
      }
   }

   type ContainsFn = unsafe extern "C" fn(*const [Str; 2], usize, usize) -> bool;

   static FALLBACK_TABLE: AtomicUsize = AtomicUsize::new(0);
   static CONTAINS: OnceLock<ContainsFn> = OnceLock::new();

   fn allow_avdec_h264(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let found = crate::located::get("locate::video_fallbacks", || {
         phoenix_sigs::locate::video::video_fallbacks(ix)
      });
      let found = match found {
         Ok(found) => found,
         Err(err) => {
            log::warn!("desktop video: {err}, avdec_h264 stays refused");
            return;
         },
      };
      FALLBACK_TABLE.store(found.table, Ordering::Release);
      let Some(trampoline) = (unsafe {
         crate::hook::<ContainsFn>(
            image,
            found.contains,
            contains_detour as *const () as usize,
            "desktop video",
         )
      }) else {
         return;
      };
      let _ = CONTAINS.set(trampoline);
      log::info!("desktop video: avdec_h264 allowed @ {:#x}", found.contains);
   }

   unsafe extern "C" fn contains_detour(key: *const [Str; 2], table: usize, len: usize) -> bool {
      if table == FALLBACK_TABLE.load(Ordering::Acquire) {
         let [plugin, element] = unsafe { &*key };
         if unsafe { plugin.is(b"libav") && element.is(b"avdec_h264") } {
            return true;
         }
      }
      let Some(contains) = CONTAINS.get() else {
         return false;
      };
      unsafe { contains(key, table, len) }
   }

   type CapsFromStringFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;

   static CAPS_FROM_STRING: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

   fn offer_system_frames() {
      let lib = unsafe { libc::dlopen(c"libgstreamer-1.0.so.0".as_ptr(), libc::RTLD_NOW) };
      if lib.is_null() {
         log::info!("desktop video: no libgstreamer, zero-copy caps stay");
         return;
      }
      let target = NonNull::new(unsafe { libc::dlsym(lib, c"gst_caps_from_string".as_ptr()) });
      let detour = NonNull::new((caps_from_string_detour as *const ()).cast_mut().cast());
      let (Some(target), Some(detour)) = (target, detour) else {
         log::warn!("desktop video: libgstreamer has no gst_caps_from_string");
         return;
      };
      match unsafe { Inline::attach_into(target, detour, &CAPS_FROM_STRING) } {
         Ok(_) => log::info!("desktop video: zero-copy sink also takes system memory"),
         Err(err) => log::warn!("desktop video: {err}"),
      }
   }

   unsafe extern "C" fn caps_from_string_detour(text: *const c_char) -> *mut c_void {
      const ZERO_COPY: &[u8] = b"video/x-raw(memory:DMABuf),format=DMA_DRM,";
      const SYSTEM: &[u8] = b";video/x-raw,format=(string){NV12,I420}";
      let original = unsafe {
         std::mem::transmute::<*mut c_void, CapsFromStringFn>(
            CAPS_FROM_STRING.load(Ordering::Acquire),
         )
      };
      if !text.is_null() {
         let caps = unsafe { CStr::from_ptr(text) }.to_bytes();
         if caps.starts_with(ZERO_COPY) {
            let both = [caps, SYSTEM, b"\0"].concat();
            return unsafe { original(both.as_ptr().cast()) };
         }
      }
      unsafe { original(text) }
   }

   #[repr(C)]
   #[derive(Clone, Copy)]
   struct DisplayRc {
      ptr:    usize,
      vtable: usize,
   }

   #[repr(C)]
   struct DisplayVec {
      cap: usize,
      ptr: *const DisplayRc,
      len: usize,
   }

   type PrimaryDisplayFn = unsafe extern "C" fn(*const u8) -> DisplayRc;
   type DisplaysFn = unsafe extern "C" fn(*mut DisplayVec, *const u8);

   struct PrimaryDisplay {
      orig:     PrimaryDisplayFn,
      displays: DisplaysFn,
   }

   static PRIMARY_DISPLAY: OnceLock<PrimaryDisplay> = OnceLock::new();
   static FALLBACK_DISPLAY: OnceLock<Option<(usize, usize)>> = OnceLock::new();

   unsafe extern "C" fn primary_display_detour(platform: *const u8) -> DisplayRc {
      let Some(hook) = PRIMARY_DISPLAY.get() else {
         return DisplayRc {
            ptr:    0,
            vtable: 0,
         };
      };
      let primary = unsafe { (hook.orig)(platform) };
      if primary.ptr != 0 {
         return primary;
      }
      let Some((ptr, vtable)) = *FALLBACK_DISPLAY.get_or_init(|| first_display(hook, platform))
      else {
         return primary;
      };
      unsafe { *(ptr as *mut usize) += 1 };
      DisplayRc {
         ptr,
         vtable,
      }
   }

   fn first_display(hook: &PrimaryDisplay, platform: *const u8) -> Option<(usize, usize)> {
      let mut displays = DisplayVec {
         cap: 0,
         ptr: std::ptr::null(),
         len: 0,
      };
      unsafe { (hook.displays)(&raw mut displays, platform) };
      if displays.len == 0
         || displays.cap < displays.len
         || displays.ptr.is_null()
         || !displays.ptr.is_aligned()
      {
         log::warn!("desktop overlay: displays() returned no readable Vec");
         return None;
      }
      let first = unsafe { *displays.ptr };
      log::info!(
         "desktop overlay: no primary display, using the first of {}",
         displays.len
      );
      Some((first.ptr, first.vtable))
   }

   fn install_primary_display(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let found = crate::located::PRIMARY_DISPLAY.get(ix);
      let found = match found {
         Ok(found) => found,
         Err(err) => {
            log::warn!("desktop overlay: {err}");
            return;
         },
      };
      let displays = if crate::X86_CODE {
         Some(found.displays)
      } else {
         phoenix_hook::image::sret_caller(found.displays)
      };
      let Some(displays) = displays else {
         log::warn!("desktop overlay: no memory for a displays thunk");
         return;
      };
      let trampoline = match unsafe {
         image.hook_entry(
            found.primary_display,
            primary_display_detour as *const () as usize,
         )
      } {
         Ok(trampoline) => trampoline,
         Err(err) => {
            log::warn!("desktop overlay: {err}");
            return;
         },
      };
      let _ = PRIMARY_DISPLAY.set(unsafe {
         PrimaryDisplay {
            orig:     std::mem::transmute::<usize, PrimaryDisplayFn>(trampoline),
            displays: std::mem::transmute::<usize, DisplaysFn>(displays),
         }
      });
      log::info!(
         "desktop overlay: hooked primary_display @ {:#x}",
         found.primary_display
      );
   }

   pub struct Linux;

   impl DesktopOs for Linux {
      fn tap_modifiers() -> phoenix_runtime::TapModifiers {
         crate::shortcuts::linux::tap_modifiers()
      }

      fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
         skip_va_scaler(image, ix);
         allow_avdec_h264(image, ix);
         offer_system_frames();
         #[cfg(target_arch = "x86_64")]
         check_http_video_source(image, ix);
         install_primary_display(image, ix);
         let found = crate::located::WAYLAND_FRAME.get(ix);
         let found = match found {
            Ok(found) => found,
            Err(err) => {
               log::warn!("desktop redraw: {err}, plugin UI waits for the next frame");
               return;
            },
         };
         let trampoline =
            match unsafe { image.hook_entry(found.frame, frame_detour as *const () as usize) } {
               Ok(trampoline) => trampoline,
               Err(err) => {
                  log::warn!("desktop redraw: {err}");
                  return;
               },
            };
         let _ = FRAME.set(unsafe {
            Frame {
               orig:         std::mem::transmute::<usize, FrameFn>(trampoline),
               force_render: found.force_render,
               ping:         std::mem::transmute::<usize, PingFn>(found.ping),
            }
         });
         log::info!("desktop redraw: hooked Wayland frame @ {:#x}", found.frame);
      }

      fn force_redraw(_validation_offset: usize) {
         FORCE_UNTIL.store(now_ms() + FORCE_MS, Ordering::Release);
         Self::request_frames();
      }

      fn request_frames() {
         let windows = WINDOWS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
         if windows.is_empty() {
            crate::redraw::invalidate_all();
            return;
         }
         let Some(frame) = FRAME.get() else {
            return;
         };
         for window in windows {
            request_frame(frame, window);
         }
      }

      fn frame_again() {
         AGAIN_WANTED.set(true);
      }

      fn current_thread_id() -> u32 {
         unsafe { libc::gettid() }.cast_unsigned()
      }

      fn image_base(image: &Image<'_>) -> usize {
         image
            .segments
            .iter()
            .map(|segment| segment.addr)
            .min()
            .map_or(0, |addr| addr & !0xFFF)
      }

      fn read_memory(addr: usize, len: usize) -> Option<Vec<u8>> {
         x86::read_memory(addr, len)
      }

      fn system() -> String {
         let distro = std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|release| {
               release.lines().find_map(|line| {
                  line
                     .strip_prefix("PRETTY_NAME=")
                     .map(|name| name.trim_matches('"').to_owned())
               })
            })
            .unwrap_or_else(|| "Linux".to_owned());
         let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
         format!("{distro}, kernel {}", kernel.trim())
      }

      fn primary_held() -> Option<bool> {
         None
      }
   }
}

#[cfg(target_os = "macos")]
mod macos {
   use std::ffi::{
      CStr,
      CString,
      c_char,
      c_int,
      c_void,
   };

   use phoenix_hook::{
      image::Image,
      x86,
   };
   use phoenix_sigs::locate::macos::{
      RELAUNCH_SCRIPT,
      Relaunch,
   };

   use super::DesktopOs;

   pub struct Macos;

   #[link(name = "CoreGraphics", kind = "framework")]
   unsafe extern "C" {
      fn CGEventSourceFlagsState(state: i32) -> u64;
   }

   unsafe extern "C" {
      fn getsectiondata(
         header: *const c_void,
         segment: *const c_char,
         section: *const c_char,
         size: *mut libc::c_ulong,
      ) -> *mut u8;
   }

   impl DesktopOs for Macos {
      fn tap_modifiers() -> phoenix_runtime::TapModifiers {
         let flags = unsafe { CGEventSourceFlagsState(1) };
         phoenix_runtime::TapModifiers {
            ctrl:  flags & (1 << 20) != 0,
            shift: flags & (1 << 17) != 0,
         }
      }

      fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
         match crate::located::get("macos::relaunch", || {
            phoenix_sigs::locate::macos::relaunch(ix)
         }) {
            Ok(Relaunch::Script(at)) => rewrite_relaunch_script(image, at),
            Ok(Relaunch::Helper(_)) => redirect_relaunch_helper(image),
            Err(err) => log::warn!("relaunch: {err}, an update restarts without Velacord"),
         }
      }

      fn force_redraw(_validation_offset: usize) {
         phoenix_ui_desktop::redraw_windows();
      }

      fn current_thread_id() -> u32 {
         let mut id = 0u64;
         unsafe { libc::pthread_threadid_np(0, &raw mut id) };
         #[expect(
            clippy::cast_possible_truncation,
            reason = "thread ids count up from boot and stay far below 2^32"
         )]
         let id = id as u32;
         id
      }

      fn image_base(image: &Image<'_>) -> usize {
         let Some(inside) = image.segments.first().map(|segment| segment.addr) else {
            return 0;
         };
         let mut info = libc::Dl_info {
            dli_fname: std::ptr::null(),
            dli_fbase: std::ptr::null_mut(),
            dli_sname: std::ptr::null(),
            dli_saddr: std::ptr::null_mut(),
         };
         if unsafe { libc::dladdr(inside as *const libc::c_void, &raw mut info) } == 0 {
            return 0;
         }
         info.dli_fbase.addr()
      }

      fn read_memory(addr: usize, len: usize) -> Option<Vec<u8>> {
         x86::read_memory(addr, len)
      }

      fn system() -> String {
         let mut buf = [0u8; 32];
         let mut len = buf.len();
         let ok = unsafe {
            libc::sysctlbyname(
               c"kern.osproductversion".as_ptr(),
               buf.as_mut_ptr().cast(),
               &raw mut len,
               std::ptr::null_mut(),
               0,
            )
         } == 0;
         let version = buf.get(..len).filter(|_| ok).map(|bytes| {
            String::from_utf8_lossy(bytes).trim_end_matches('\0').to_owned()
         });
         format!("macOS {}", version.unwrap_or_default())
      }

      fn primary_held() -> Option<bool> {
         None
      }
   }

   fn rewrite_relaunch_script(image: &Image<'static>, at: usize) {
      const SCRIPT: &[u8] =
         br#"while kill -0 $0 2>&-;do sleep .2;done;/usr/bin/open -n "${VELACORD:-$1}";rm -rf "$2""#;

      let mut script = SCRIPT.to_vec();
      script.resize(RELAUNCH_SCRIPT.len(), b' ');
      match unsafe { image.write_code(at, &script) } {
         Ok(()) => log::info!("relaunch: Discord's updater restarts through Velacord"),
         Err(err) => log::warn!("relaunch: {err}"),
      }
   }

   fn redirect_relaunch_helper(image: &Image<'static>) {
      if std::env::var_os("VELACORD").is_none() {
         log::warn!("relaunch: no VELACORD launcher, an update restarts without Velacord");
         return;
      }
      let header = Macos::image_base(image);
      let mut len: libc::c_ulong = 0;
      let start = unsafe {
         getsectiondata(
            header as *const c_void,
            c"__DATA_CONST".as_ptr(),
            c"__got".as_ptr(),
            &raw mut len,
         )
      };
      if header == 0 || start.is_null() {
         log::warn!("relaunch: Discord has no __got, an update restarts without Velacord");
         return;
      }
      let start = start.addr();
      let len = usize::try_from(len).unwrap_or(0);
      let target = libc::posix_spawnp as *const () as usize;
      let slots = (start..start + len)
         .step_by(size_of::<usize>())
         .filter(|&slot| image.read_usize(slot) == Some(target))
         .map(|slot| (slot, spawnp as *const () as usize))
         .collect::<Vec<_>>();
      if slots.is_empty() {
         log::warn!(
            "relaunch: Discord doesn't import posix_spawnp, an update restarts without Velacord"
         );
         return;
      }
      match unsafe { image.swap_words(&slots) } {
         Ok(_) => log::info!("relaunch: Discord's relaunch helper restarts through Velacord"),
         Err(err) => log::warn!("relaunch: {err}"),
      }
   }

   unsafe extern "C" fn spawnp(
      pid: *mut libc::pid_t,
      file: *const c_char,
      actions: *const libc::posix_spawn_file_actions_t,
      attrs: *const libc::posix_spawnattr_t,
      argv: *const *mut c_char,
      envp: *const *mut c_char,
   ) -> c_int {
      const WAITER: &CStr =
         c"while kill -0 $0 2>&-;do sleep .2;done;exec /usr/bin/open -n \"$VELACORD\"";

      if unsafe { relaunches(argv) }
         && let Ok(waited) = CString::new(std::process::id().to_string())
      {
         log::info!("relaunch: Discord restarts through Velacord's launcher");
         let shell = c"/bin/sh";
         let waiter = [
            shell.as_ptr().cast_mut(),
            c"-c".as_ptr().cast_mut(),
            WAITER.as_ptr().cast_mut(),
            waited.as_ptr().cast_mut(),
            std::ptr::null_mut(),
         ];
         return unsafe {
            libc::posix_spawnp(pid, shell.as_ptr(), actions, attrs, waiter.as_ptr(), envp)
         };
      }
      unsafe { libc::posix_spawnp(pid, file, actions, attrs, argv, envp) }
   }

   unsafe fn relaunches(argv: *const *mut c_char) -> bool {
      let arg = |index: usize| unsafe {
         let at = *argv.add(index);
         (!at.is_null()).then(|| CStr::from_ptr(at).to_bytes())
      };
      !argv.is_null()
         && arg(0).is_some()
         && arg(1) == Some(b"--phoenix-mac-relaunch".as_slice())
         && matches!(arg(2), Some(b"update" | b"restart"))
   }
}
