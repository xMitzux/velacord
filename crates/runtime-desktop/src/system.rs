use std::{
   io,
   path::Path,
   process::Command,
};

use phoenix_runtime::Denied;
#[cfg(not(any(windows, target_os = "linux")))]
use phoenix_runtime::MemoryUse;

#[cfg(target_os = "linux")]
#[path = "system/linux.rs"]
mod linux;
#[cfg(any(target_os = "linux", test))]
#[path = "system/proc.rs"]
mod proc;

#[cfg(target_os = "linux")]
pub use linux::{
   idle_ms,
   memory_use,
   running_programs,
   trim_memory,
};

#[cfg(target_os = "linux")]
pub use crate::shortcuts::linux::window_focused;

#[cfg(windows)]
mod windows {
   use std::{
      ffi::c_void,
      sync::{
         Mutex,
         PoisonError,
      },
      time::{
         Duration,
         Instant,
      },
   };

   use phoenix_runtime::{
      Denied,
      MemoryUse,
   };

   const WDA_NONE: u32 = 0;
   const WDA_MONITOR: u32 = 1;
   const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;
   const SNAPSHOT_PROCESSES: u32 = 2;
   const QUERY_LIMITED: u32 = 0x1000;
   const INVALID_HANDLE: isize = -1;
   const MB: u64 = 1024 * 1024;

   #[repr(C)]
   #[derive(Default)]
   struct Counters {
      size:                u32,
      page_faults:         u32,
      peak_working_set:    usize,
      working_set:         usize,
      peak_paged_pool:     usize,
      paged_pool:          usize,
      peak_non_paged_pool: usize,
      non_paged_pool:      usize,
      pagefile:            usize,
      peak_pagefile:       usize,
      private_usage:       usize,
      private_working_set: usize,
      shared_commit:       u64,
   }

   #[repr(C)]
   struct ProcessEntry {
      size:     u32,
      usage:    u32,
      pid:      u32,
      heap:     usize,
      module:   u32,
      threads:  u32,
      parent:   u32,
      priority: i32,
      flags:    u32,
      exe:      [u16; 260],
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

   #[link(name = "user32")]
   unsafe extern "system" {
      fn EnumWindows(cb: unsafe extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
      fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
      fn GetClassNameW(hwnd: isize, buf: *mut u16, max_count: i32) -> i32;
      fn SetWindowDisplayAffinity(hwnd: isize, affinity: u32) -> i32;
      fn GetForegroundWindow() -> isize;
      fn IsWindowVisible(hwnd: isize) -> i32;
      fn IsIconic(hwnd: isize) -> i32;
      fn GetWindowRect(hwnd: isize, rect: *mut [i32; 4]) -> i32;
      fn GetClientRect(hwnd: isize, rect: *mut Client) -> i32;
      fn GetDpiForWindow(hwnd: isize) -> u32;
      fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
      fn SetForegroundWindow(hwnd: isize) -> i32;
      fn PeekMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
      fn GetLastInputInfo(info: *mut LastInput) -> i32;
      fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
   }

   #[repr(C)]
   #[derive(Default)]
   struct Client {
      left:   i32,
      top:    i32,
      right:  i32,
      bottom: i32,
   }

   #[repr(C)]
   struct LastInput {
      size: u32,
      time: u32,
   }

   #[repr(C)]
   #[derive(Default)]
   struct Installed {
      size:  u32,
      load:  u32,
      bytes: [u64; 7],
   }

   const COMMITTED: u32 = 0x1000;
   const PRIVATE: u32 = 0x2_0000;
   const UNREADABLE: u32 = 0x100 | 0x01;
   const EXECUTABLE: u32 = 0xF0;

   #[repr(C)]
   #[derive(Default)]
   struct Region {
      base:          usize,
      allocation:    usize,
      first_protect: u32,
      partition:     u16,
      size:          usize,
      state:         u32,
      protect:       u32,
      kind:          u32,
   }

   impl Region {
      const fn holds_data(&self) -> bool {
         self.state == COMMITTED
            && self.kind == PRIVATE
            && self.protect & (UNREADABLE | EXECUTABLE) == 0
      }
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetCurrentProcess() -> isize;
      fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
      fn CloseHandle(handle: isize) -> i32;
      fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, size: u32) -> i32;
      fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
      fn GetProcessTimes(
         process: isize,
         started: *mut u64,
         ended: *mut u64,
         kernel: *mut u64,
         user: *mut u64,
      ) -> i32;
      fn Process32FirstW(snapshot: isize, entry: *mut ProcessEntry) -> i32;
      fn Process32NextW(snapshot: isize, entry: *mut ProcessEntry) -> i32;
      fn GetProcessHeap() -> *mut c_void;
      fn HeapCompact(heap: *mut c_void, flags: u32) -> usize;
      fn GlobalMemoryStatusEx(status: *mut Installed) -> i32;
      fn VirtualQuery(at: usize, region: *mut Region, size: usize) -> usize;
      fn VirtualLock(at: usize, size: usize) -> i32;
      fn VirtualUnlock(at: usize, size: usize) -> i32;
      fn GetTickCount() -> u32;
      fn LoadLibraryW(name: *const u16) -> *mut u8;
      fn VirtualProtect(at: *mut c_void, size: usize, protect: u32, old: *mut u32) -> i32;
   }

   unsafe extern "system" fn collect_window(hwnd: isize, lparam: isize) -> i32 {
      let found = unsafe { &mut *(lparam as *mut Vec<isize>) };
      if ours(hwnd) {
         found.push(hwnd);
      }
      1
   }

   fn windows() -> Vec<isize> {
      let mut found = Vec::new();
      unsafe { EnumWindows(collect_window, (&raw mut found).addr().cast_signed()) };
      found
   }

   pub fn hide_from_capture(on: bool) -> Result<(), Denied> {
      let windows = windows();
      if windows.is_empty() {
         return Err(Denied::Failed);
      }
      let mut applied = false;
      for hwnd in windows {
         let done = unsafe {
            if on {
               SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0
                  || SetWindowDisplayAffinity(hwnd, WDA_MONITOR) != 0
            } else {
               SetWindowDisplayAffinity(hwnd, WDA_NONE) != 0
            }
         };
         applied |= done;
      }
      if applied { Ok(()) } else { Err(Denied::Failed) }
   }

   fn area(hwnd: isize) -> i64 {
      let mut rect = [0i32; 4];
      if unsafe { GetWindowRect(hwnd, &raw mut rect) } == 0 {
         return 0;
      }
      i64::from(rect[2] - rect[0]) * i64::from(rect[3] - rect[1])
   }

   pub fn main_window() -> Option<isize> {
      let all = windows();
      let front = unsafe { GetForegroundWindow() };
      if all.contains(&front) {
         return Some(front);
      }
      all.iter()
         .copied()
         .filter(|&hwnd| unsafe { IsWindowVisible(hwnd) } != 0)
         .max_by_key(|&hwnd| area(hwnd))
         .or_else(|| all.first().copied())
   }

   #[expect(
      clippy::cast_precision_loss,
      reason = "window sizes stay far below 2^24"
   )]
   pub fn client_size() -> Option<[f32; 2]> {
      use std::sync::atomic::{
         AtomicIsize,
         Ordering,
      };
      static WINDOW: AtomicIsize = AtomicIsize::new(0);
      let size = |hwnd: isize| {
         let mut rect = Client::default();
         if hwnd == 0
            || unsafe { GetClientRect(hwnd, &raw mut rect) } == 0
            || rect.right <= rect.left
            || rect.bottom <= rect.top
         {
            return None;
         }
         let scale = (unsafe { GetDpiForWindow(hwnd) }.max(96) as f32) / 96.0;
         Some([
            (rect.right - rect.left) as f32 / scale,
            (rect.bottom - rect.top) as f32 / scale,
         ])
      };
      let held = WINDOW.load(Ordering::Acquire);
      if held != 0 && unsafe { IsWindowVisible(held) } != 0 && ours(held) {
         return size(held);
      }
      let hwnd = windows()
         .into_iter()
         .filter(|&hwnd| unsafe { IsWindowVisible(hwnd) } != 0)
         .max_by_key(|&hwnd| area(hwnd))?;
      WINDOW.store(hwnd, Ordering::Release);
      size(hwnd)
   }

   pub fn press_escape() -> bool {
      const WM_KEYDOWN: u32 = 0x100;
      const WM_KEYUP: u32 = 0x101;
      const VK_ESCAPE: usize = 0x1B;
      const DOWN: isize = 0x0001_0001;
      const UP: isize = 0xC001_0001;
      let Some(hwnd) = main_window() else {
         return false;
      };
      let down = unsafe { PostMessageW(hwnd, WM_KEYDOWN, VK_ESCAPE, DOWN) };
      let up = unsafe { PostMessageW(hwnd, WM_KEYUP, VK_ESCAPE, UP) };
      down != 0 && up != 0
   }

   pub fn bring_to_front() {
      const SW_SHOW: i32 = 5;
      const SW_RESTORE: i32 = 9;
      let Some(hwnd) = main_window() else {
         return;
      };
      unsafe {
         if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
         } else if IsWindowVisible(hwnd) == 0 {
            ShowWindow(hwnd, SW_SHOW);
         }
         SetForegroundWindow(hwnd);
      }
   }

   pub fn window_minimized() -> Option<bool> {
      let all = windows();
      if all.is_empty() {
         return None;
      }
      Some(
         !all
            .iter()
            .any(|&hwnd| unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 }),
      )
   }

   pub fn idle_ms() -> Option<u32> {
      let mut info = LastInput {
         size: u32::try_from(size_of::<LastInput>()).ok()?,
         time: 0,
      };
      (unsafe { GetLastInputInfo(&raw mut info) } != 0)
         .then(|| unsafe { GetTickCount() }.wrapping_sub(info.time))
   }

   pub fn running_programs(names: &[String]) -> Vec<String> {
      let snapshot = unsafe { CreateToolhelp32Snapshot(SNAPSHOT_PROCESSES, 0) };
      if snapshot == INVALID_HANDLE || snapshot == 0 {
         return Vec::new();
      }
      let mut entry = ProcessEntry {
         size:     u32::try_from(size_of::<ProcessEntry>()).unwrap_or(0),
         usage:    0,
         pid:      0,
         heap:     0,
         module:   0,
         threads:  0,
         parent:   0,
         priority: 0,
         flags:    0,
         exe:      [0; 260],
      };
      let mut found: Vec<String> = Vec::new();
      let mut more = unsafe { Process32FirstW(snapshot, &raw mut entry) } != 0;
      while more {
         let length = entry
            .exe
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(entry.exe.len());
         let exe = String::from_utf16_lossy(&entry.exe[..length]).to_lowercase();
         if names.contains(&exe) && !found.contains(&exe) {
            found.push(exe);
         }
         more = unsafe { Process32NextW(snapshot, &raw mut entry) } != 0;
      }
      unsafe { CloseHandle(snapshot) };
      found
   }

   pub fn window_focused() -> Option<bool> {
      let front = unsafe { GetForegroundWindow() };
      if front == 0 {
         return Some(false);
      }
      let mut pid = 0u32;
      unsafe { GetWindowThreadProcessId(front, &raw mut pid) };
      Some(pid == std::process::id())
   }

   fn used_by(process: isize) -> Option<u64> {
      let mut counters = Counters::default();
      let full = u32::try_from(size_of::<Counters>()).ok()?;
      counters.size = full;
      if unsafe { K32GetProcessMemoryInfo(process, &raw mut counters, full) } != 0
         && counters.private_working_set > 0
      {
         return Some(counters.private_working_set as u64);
      }
      let short =
         u32::try_from(size_of::<Counters>() - size_of::<usize>() - size_of::<u64>()).ok()?;
      counters.size = short;
      (unsafe { K32GetProcessMemoryInfo(process, &raw mut counters, short) } != 0)
         .then_some(counters.working_set as u64)
   }

   fn descendants() -> Vec<u32> {
      let snapshot = unsafe { CreateToolhelp32Snapshot(SNAPSHOT_PROCESSES, 0) };
      if snapshot == INVALID_HANDLE || snapshot == 0 {
         return Vec::new();
      }
      let mut links = Vec::new();
      let mut entry = ProcessEntry {
         size:     u32::try_from(size_of::<ProcessEntry>()).unwrap_or(0),
         usage:    0,
         pid:      0,
         heap:     0,
         module:   0,
         threads:  0,
         parent:   0,
         priority: 0,
         flags:    0,
         exe:      [0; 260],
      };
      let mut more = unsafe { Process32FirstW(snapshot, &raw mut entry) } != 0;
      while more {
         links.push((entry.pid, entry.parent));
         more = unsafe { Process32NextW(snapshot, &raw mut entry) } != 0;
      }
      unsafe { CloseHandle(snapshot) };
      family(&links, std::process::id(), started_at)
   }

   fn helpers() -> Vec<(u32, u64)> {
      const LOOK_AGAIN: Duration = Duration::from_secs(30);
      static KNOWN: Mutex<Option<(Instant, Vec<(u32, u64)>)>> = Mutex::new(None);
      let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some((at, helpers)) = &*known
         && at.elapsed() < LOOK_AGAIN
      {
         return helpers.clone();
      }
      let helpers = descendants()
         .into_iter()
         .filter_map(|pid| Some((pid, started_at(pid)?)))
         .collect::<Vec<_>>();
      *known = Some((Instant::now(), helpers.clone()));
      helpers
   }

   fn started_at(pid: u32) -> Option<u64> {
      let process = unsafe { OpenProcess(QUERY_LIMITED, 0, pid) };
      if process == 0 {
         return None;
      }
      let (mut started, mut ended, mut kernel, mut user) = (0, 0, 0, 0);
      let known = unsafe {
         GetProcessTimes(
            process,
            &raw mut started,
            &raw mut ended,
            &raw mut kernel,
            &raw mut user,
         )
      } != 0;
      unsafe { CloseHandle(process) };
      known.then_some(started)
   }

   pub(super) fn family(
      links: &[(u32, u32)],
      root: u32,
      started_at: impl Fn(u32) -> Option<u64>,
   ) -> Vec<u32> {
      let mut found = vec![(root, started_at(root).unwrap_or(0))];
      let mut at = 0;
      while let Some(&(parent, parent_started)) = found.get(at) {
         for &(pid, of) in links {
            if of == parent
               && pid != 0
               && !found.iter().any(|&(known, _)| known == pid)
               && let Some(started) = started_at(pid)
               && started >= parent_started
            {
               found.push((pid, started));
            }
         }
         at += 1;
      }
      found.into_iter().skip(1).map(|(pid, _)| pid).collect()
   }

   pub fn own_memory_mb() -> Option<u32> {
      let bytes = used_by(unsafe { GetCurrentProcess() })?;
      Some(u32::try_from(bytes.div_ceil(MB)).unwrap_or(u32::MAX))
   }

   pub fn memory_load() -> Option<u32> {
      let mut installed = Installed {
         size: u32::try_from(size_of::<Installed>()).ok()?,
         ..Installed::default()
      };
      (unsafe { GlobalMemoryStatusEx(&raw mut installed) } != 0).then_some(installed.load)
   }

   pub fn memory_use() -> Option<MemoryUse> {
      let window = used_by(unsafe { GetCurrentProcess() })?;
      let mut total = window;
      for (pid, started) in helpers() {
         if started_at(pid) != Some(started) {
            continue;
         }
         let process = unsafe { OpenProcess(QUERY_LIMITED, 0, pid) };
         if process == 0 {
            continue;
         }
         total += used_by(process).unwrap_or(0);
         unsafe { CloseHandle(process) };
      }
      let mb = |bytes: u64| u32::try_from(bytes.div_ceil(MB)).unwrap_or(u32::MAX);
      Some(MemoryUse {
         window_mb: mb(window),
         total_mb:  mb(total),
      })
   }

   fn ours(hwnd: isize) -> bool {
      let mut pid = 0u32;
      let mut class = [0u16; 32];
      let length = unsafe {
         GetWindowThreadProcessId(hwnd, &raw mut pid);
         GetClassNameW(hwnd, class.as_mut_ptr(), 32)
      };
      let length = usize::try_from(length).unwrap_or(0);
      pid == std::process::id()
         && class
            .get(..length)
            .is_some_and(|name| name.iter().copied().eq("Zed::Window".encode_utf16()))
   }

   const WM_SYSCOMMAND: u32 = 0x0112;

   unsafe extern "system" fn keep_syscommand(
      msg: *mut Msg,
      hwnd: isize,
      min: u32,
      max: u32,
      remove: u32,
   ) -> i32 {
      if min == WM_SYSCOMMAND && max == WM_SYSCOMMAND && remove & 1 != 0 {
         return 0;
      }
      unsafe { PeekMessageW(msg, hwnd, min, max, remove) }
   }

   unsafe fn ascii_at(base: *const u8, rva: u32) -> &'static [u8] {
      unsafe { std::ffi::CStr::from_ptr(base.add(rva as usize).cast()) }.to_bytes()
   }

   unsafe fn peek_slots(base: *const u8) -> Vec<*mut usize> {
      const ORDINAL: u64 = 1 << 63;
      let read32 = |at: usize| unsafe { base.add(at).cast::<u32>().read_unaligned() };
      let read64 = |at: usize| unsafe { base.add(at).cast::<u64>().read_unaligned() };
      let mut slots = Vec::new();
      let optional = read32(0x3c) as usize + 24;
      let tables = [
         (read32(optional + 120), 20usize, 0usize, 16usize, 12usize),
         (read32(optional + 216), 32, 16, 12, 4),
      ];
      for (dir, stride, names_at, slots_at, dll_at) in tables {
         if dir == 0 {
            continue;
         }
         let mut entry = dir as usize;
         while read32(entry + dll_at) != 0 {
            let names = read32(entry + names_at) as usize;
            let iat = read32(entry + slots_at) as usize;
            if names != 0 && iat != 0 {
               let mut i = 0;
               loop {
                  let name = read64(names + i * 8);
                  if name == 0 {
                     break;
                  }
                  if name & ORDINAL == 0
                     && unsafe { ascii_at(base, name as u32 + 2) } == b"PeekMessageW"
                  {
                     slots.push(unsafe { base.add(iat + i * 8) }.cast_mut().cast());
                  }
                  i += 1;
               }
            }
            entry += stride;
         }
      }
      slots
   }

   pub fn keep_restore_clicks() {
      const PAGE_READWRITE: u32 = 4;
      let name = "combase.dll".encode_utf16().chain([0]).collect::<Vec<_>>();
      let base = unsafe { LoadLibraryW(name.as_ptr()) };
      if base.is_null() {
         log::warn!("window: combase not found, taskbar clicks stay unguarded");
         return;
      }
      let slots = unsafe { peek_slots(base) };
      let mut kept = 0;
      for slot in &slots {
         let mut old = 0u32;
         if unsafe { VirtualProtect(slot.cast(), 8, PAGE_READWRITE, &raw mut old) } == 0 {
            continue;
         }
         unsafe { slot.write_volatile(keep_syscommand as *const () as usize) };
         unsafe { VirtualProtect(slot.cast(), 8, old, &raw mut old) };
         kept += 1;
      }
      if kept == 0 {
         log::warn!("window: could not guard taskbar clicks during system calls");
      } else {
         log::info!("window: taskbar clicks stay queued during system calls");
      }
   }

   pub fn trim_memory() -> Result<(), Denied> {
      let heap = unsafe { GetProcessHeap() };
      if !heap.is_null() {
         unsafe { HeapCompact(heap, 0) };
      }
      let mut region = Region::default();
      let mut at = 0usize;
      let mut rested = 0usize;
      while unsafe { VirtualQuery(at, &raw mut region, size_of::<Region>()) } != 0 {
         if region.holds_data() {
            let was_locked = unsafe { VirtualUnlock(region.base, region.size) } != 0;
            if was_locked {
               unsafe { VirtualLock(region.base, region.size) };
            }
            rested += region.size;
         }
         let Some(next) = region
            .base
            .checked_add(region.size)
            .filter(|next| *next > at)
         else {
            break;
         };
         at = next;
      }
      if rested == 0 {
         Err(Denied::Failed)
      } else {
         Ok(())
      }
   }
}

#[cfg(windows)]
pub use windows::{
   bring_to_front,
   client_size,
   hide_from_capture,
   idle_ms,
   keep_restore_clicks,
   main_window,
   memory_load,
   memory_use,
   own_memory_mb,
   press_escape,
   running_programs,
   trim_memory,
   window_focused,
   window_minimized,
};

#[cfg(not(windows))]
pub const fn bring_to_front() {}

#[cfg(not(windows))]
pub const fn press_escape() -> bool {
   false
}

#[cfg(not(windows))]
pub const fn window_minimized() -> Option<bool> {
   None
}

#[cfg(not(any(windows, target_os = "linux")))]
pub const fn idle_ms() -> Option<u32> {
   None
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn running_programs(_names: &[String]) -> Vec<String> {
   Vec::new()
}

#[cfg(not(windows))]
pub const fn hide_from_capture(_on: bool) -> Result<(), Denied> {
   Err(Denied::NotOnThisPlatform)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub const fn window_focused() -> Option<bool> {
   None
}

#[cfg(not(any(windows, target_os = "linux")))]
pub const fn memory_use() -> Option<MemoryUse> {
   None
}

#[cfg(not(any(windows, target_os = "linux")))]
pub const fn trim_memory() -> Result<(), Denied> {
   Err(Denied::NotOnThisPlatform)
}

#[cfg(windows)]
pub fn open_in_client(exe: &Path, link: &str) -> io::Result<()> {
   Command::new(exe)
      .args(["--url", "--", link])
      .spawn()
      .map(drop)
}

#[cfg(target_os = "macos")]
pub fn open_in_client(exe: &Path, link: &str) -> io::Result<()> {
   let mut open = Command::new("/usr/bin/open");
   if let Some(app) = exe
      .ancestors()
      .find(|dir| dir.extension().is_some_and(|kind| kind == "app"))
   {
      open.arg("-a").arg(app);
   }
   reaped(open.arg(link))
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn open_in_client(exe: &Path, link: &str) -> io::Result<()> {
   reaped(phoenix_ui_desktop::quiet(exe).args(["--url", "--", link]))
}

#[cfg(not(windows))]
fn reaped(command: &mut Command) -> io::Result<()> {
   let mut child = command.spawn()?;
   std::thread::Builder::new()
      .name("velacord-child".to_owned())
      .spawn(move || {
         if let Err(err) = child.wait() {
            log::warn!("waiting for a helper: {err}");
         }
      })
      .map(drop)
}

#[cfg(windows)]
pub fn restart_in_background() -> Result<(), Denied> {
   crate::restart::restart_in_background().map_err(|err| {
      log::warn!("restart in the background: {err}");
      Denied::Failed
   })
}

#[cfg(not(windows))]
pub const fn restart_in_background() -> Result<(), Denied> {
   Err(Denied::NotOnThisPlatform)
}

#[cfg(all(test, windows))]
mod tests {
   use super::*;

   #[test]
   fn a_cleanup_gives_memory_back_and_keeps_the_data() {
      const SIZE: usize = 64 << 20;
      let data = (0..SIZE)
         .map(|at| (at / 4096 % 251) as u8)
         .collect::<Vec<_>>();
      let before = memory_use().expect("Windows counts memory").window_mb;
      trim_memory().expect("there is data to rest");
      let after = memory_use().expect("Windows counts memory").window_mb;
      assert!(after + 48 < before, "{before} MB before, {after} MB after");
      assert!(
         data
            .iter()
            .enumerate()
            .all(|(at, byte)| usize::from(*byte) == at / 4096 % 251)
      );
   }

   #[test]
   fn a_reused_process_number_brings_no_strangers_into_the_family() {
      let links = [(20, 10), (30, 20), (40, 30), (50, 30), (60, 40), (10, 5)];
      let started = |pid: u32| {
         match pid {
            10 => Some(1000),
            20 | 30 => Some(1005),
            40 => Some(300),
            60 => Some(2000),
            _ => None,
         }
      };
      assert_eq!(windows::family(&links, 10, started), [20, 30]);
   }
}
