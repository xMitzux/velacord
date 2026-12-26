use phoenix_runtime::{
   ShareRefusal,
   StreamRefusal,
};

const SCREEN: &str = "screen-handle:";
const WINDOW: &str = "window:";

type Rect = [i32; 4];
type EachMonitor = unsafe extern "system" fn(isize, isize, *mut Rect, isize) -> i32;

#[repr(C)]
struct MonitorInfo {
   size:   u32,
   whole:  Rect,
   usable: Rect,
   flags:  u32,
}

#[link(name = "user32")]
unsafe extern "system" {
   fn EnumDisplayMonitors(device: isize, clip: *const Rect, each: EachMonitor, data: isize) -> i32;
   fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
   fn GetForegroundWindow() -> isize;
   fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
   fn IsWindow(window: isize) -> i32;
}

unsafe extern "system" fn note_monitor(
   monitor: isize,
   _device: isize,
   _area: *mut Rect,
   list: isize,
) -> i32 {
   let list = unsafe { &mut *std::ptr::with_exposed_provenance_mut::<Vec<isize>>(list.cast_unsigned()) };
   list.push(monitor);
   1
}

fn monitors() -> Vec<isize> {
   let mut list = Vec::<isize>::new();
   let data = (&raw mut list).expose_provenance().cast_signed();
   if unsafe { EnumDisplayMonitors(0, std::ptr::null(), note_monitor, data) } == 0 {
      log::warn!("sharing: Windows didn't list the screens");
   }
   list
}

pub fn screens() -> Vec<(String, String)> {
   let mut found = monitors()
      .into_iter()
      .filter_map(|monitor| {
         let mut info = MonitorInfo {
            size:   u32::try_from(size_of::<MonitorInfo>()).unwrap_or(0),
            whole:  [0; 4],
            usable: [0; 4],
            flags:  0,
         };
         (unsafe { GetMonitorInfoW(monitor, &raw mut info) } != 0).then_some((monitor, info))
      })
      .collect::<Vec<_>>();
   found.sort_by_key(|(_, info)| (info.flags & 1 == 0, info.whole[0], info.whole[1]));
   found
      .into_iter()
      .enumerate()
      .map(|(at, (monitor, info))| {
         let [left, top, right, bottom] = info.whole;
         let main = if info.flags & 1 == 1 { ", main" } else { "" };
         (
            format!("{SCREEN}{}", monitor.cast_unsigned()),
            format!("Screen {} ({} x {}{main})", at + 1, right - left, bottom - top),
         )
      })
      .collect()
}

pub fn front_window() -> Option<String> {
   let front = unsafe { GetForegroundWindow() };
   let mut process = 0;
   unsafe { GetWindowThreadProcessId(front, &raw mut process) };
   (front != 0 && process != 0 && process != std::process::id())
      .then(|| format!("{WINDOW}{}", front.cast_unsigned()))
}

fn there(source: &str) -> bool {
   let handle = |text: &str| text.parse::<usize>().ok().map(usize::cast_signed);
   if let Some(monitor) = source.strip_prefix(SCREEN).and_then(handle) {
      return monitors().contains(&monitor);
   }
   source
      .strip_prefix(WINDOW)
      .and_then(handle)
      .is_some_and(|window| unsafe { IsWindow(window) } != 0)
}

pub fn start(source: &str) -> Result<(), ShareRefusal> {
   if !crate::go_live::ready() {
      return Err(ShareRefusal::NotOnThisPlatform);
   }
   if !there(source) {
      return Err(ShareRefusal::Gone);
   }
   crate::go_live::start(source).map_err(|refused| {
      match refused {
         StreamRefusal::Unavailable => ShareRefusal::NotReady,
         StreamRefusal::NoWindow => ShareRefusal::Gone,
         StreamRefusal::Refused => ShareRefusal::Failed,
      }
   })
}

pub fn stop(key: &str) -> Result<(), ShareRefusal> {
   if !crate::go_live::ready() {
      return Err(ShareRefusal::NotOnThisPlatform);
   }
   crate::go_live::stop(key);
   Ok(())
}
