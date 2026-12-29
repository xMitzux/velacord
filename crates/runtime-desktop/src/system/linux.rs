use std::{
   collections::HashMap,
   ffi::{
      c_char,
      c_int,
      c_ulong,
      c_void,
   },
   fs,
   io::Read as _,
   process::{
      Command,
      Stdio,
   },
   ptr,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
      mpsc,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   Denied,
   MemoryUse,
};

use super::proc;

const FRESH: Duration = Duration::from_millis(500);
const STALE: Duration = Duration::from_secs(30);
const ANSWER_WAIT: Duration = Duration::from_secs(1);
const FAILURES_MOST: u32 = 3;

fn processes() -> impl Iterator<Item = u32> {
   fs::read_dir("/proc")
      .into_iter()
      .flatten()
      .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
}

pub fn running_programs(names: &[String]) -> Vec<String> {
   let mut found: Vec<String> = Vec::new();
   for pid in processes() {
      let Ok(comm) = fs::read(format!("/proc/{pid}/comm")) else {
         continue;
      };
      let exe = fs::read_link(format!("/proc/{pid}/exe")).ok();
      let cmdline = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
      let running = proc::process_names(
         &String::from_utf8_lossy(&comm),
         exe.as_deref().and_then(|exe| exe.to_str()),
         &cmdline,
      );
      for name in names {
         if !found.contains(name) && proc::wanted_by(name, &running) {
            found.push(name.clone());
         }
      }
      if found.len() == names.len() {
         break;
      }
   }
   found
}

fn used_kb(pid: u32) -> Option<u64> {
   fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
      .ok()
      .and_then(|text| proc::private_kb(&text))
      .or_else(|| proc::resident_kb(&fs::read_to_string(format!("/proc/{pid}/status")).ok()?))
}

fn descendants(of: u32) -> Vec<u32> {
   let mut children = HashMap::<u32, Vec<u32>>::new();
   for pid in processes() {
      let parent = fs::read(format!("/proc/{pid}/stat"))
         .ok()
         .and_then(|stat| proc::parent_of(&String::from_utf8_lossy(&stat)));
      if let Some(parent) = parent {
         children.entry(parent).or_default().push(pid);
      }
   }
   let mut family = Vec::new();
   let mut next = vec![of];
   while let Some(parent) = next.pop() {
      for pid in children.remove(&parent).unwrap_or_default() {
         family.push(pid);
         next.push(pid);
      }
   }
   family
}

pub fn memory_use() -> Option<MemoryUse> {
   let me = std::process::id();
   let window = used_kb(me)?;
   let total = window + descendants(me).into_iter().filter_map(used_kb).sum::<u64>();
   let mb = |kb: u64| u32::try_from(kb.div_ceil(1024)).unwrap_or(u32::MAX);
   Some(MemoryUse {
      window_mb: mb(window),
      total_mb:  mb(total),
   })
}

struct Idle {
   asked: Option<Instant>,
   last:  Option<(Instant, u64)>,
}

static IDLE: Mutex<Idle> = Mutex::new(Idle {
   asked: None,
   last:  None,
});

unsafe extern "C" {
   fn malloc_trim(pad: usize) -> c_int;
}

#[expect(clippy::unnecessary_wraps, reason = "the other systems can refuse")]
pub fn trim_memory() -> Result<(), Denied> {
   unsafe { malloc_trim(0) };
   Ok(())
}

pub fn idle_ms() -> Option<u32> {
   let asker = asker()?;
   let mut idle = IDLE.lock().unwrap_or_else(PoisonError::into_inner);
   if idle.asked.is_none_or(|asked| asked.elapsed() >= FRESH) && asker.send(()).is_ok() {
      idle.asked = Some(Instant::now());
   }
   let (at, ms) = idle.last.filter(|(at, _)| at.elapsed() < STALE)?;
   let since = u64::try_from(at.elapsed().as_millis()).ok()?;
   Some(u32::try_from(ms + since).unwrap_or(u32::MAX))
}

fn asker() -> Option<&'static mpsc::Sender<()>> {
   static ASKER: OnceLock<Option<mpsc::Sender<()>>> = OnceLock::new();
   ASKER
      .get_or_init(|| {
         let (asks, asked) = mpsc::channel();
         thread::Builder::new()
            .name("velacord-idle".to_owned())
            .spawn(move || watch(&asked))
            .map_err(|err| log::warn!("idle time: no thread: {err}"))
            .ok()?;
         Some(asks)
      })
      .as_ref()
}

fn watch(asked: &mpsc::Receiver<()>) {
   let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
   let screen = if wayland { None } else { Screen::open() };
   let mut failures = 0;
   while asked.recv().is_ok() {
      while asked.try_recv().is_ok() {}
      let ms = screen.as_ref().map_or_else(mutter_idle, Screen::idle);
      let Some(ms) = ms else {
         failures += 1;
         if failures >= FAILURES_MOST {
            log::info!("idle time: this desktop does not tell it");
            return;
         }
         continue;
      };
      failures = 0;
      IDLE.lock().unwrap_or_else(PoisonError::into_inner).last = Some((Instant::now(), ms));
   }
}

fn mutter_idle() -> Option<u64> {
   let mut child = Command::new("gdbus")
      .args([
         "call",
         "--session",
         "--timeout",
         "1",
         "--dest",
         "org.gnome.Mutter.IdleMonitor",
         "--object-path",
         "/org/gnome/Mutter/IdleMonitor/Core",
         "--method",
         "org.gnome.Mutter.IdleMonitor.GetIdletime",
      ])
      .env_remove("LD_PRELOAD")
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::null())
      .spawn()
      .ok()?;
   let started = Instant::now();
   let done = loop {
      match child.try_wait() {
         Ok(Some(status)) => break status.success(),
         Ok(None) if started.elapsed() < ANSWER_WAIT => thread::sleep(Duration::from_millis(10)),
         _ => break false,
      }
   };
   if !done {
      let _ = child.kill();
      let _ = child.wait();
      return None;
   }
   let mut answer = String::new();
   child.stdout.take()?.read_to_string(&mut answer).ok()?;
   proc::idle_answer(&answer)
}

#[repr(C)]
struct SaverInfo {
   window: c_ulong,
   state:  c_int,
   kind:   c_int,
   until:  c_ulong,
   idle:   c_ulong,
   events: c_ulong,
}

type Display = *mut c_void;

struct Screen {
   display: Display,
   root:    c_ulong,
   info:    *mut SaverInfo,
   query:   unsafe extern "C" fn(Display, c_ulong, *mut SaverInfo) -> c_int,
}

impl Screen {
   fn open() -> Option<Self> {
      unsafe {
         let x11 = libc::dlopen(c"libX11.so.6".as_ptr(), libc::RTLD_NOW);
         let saver = libc::dlopen(c"libXss.so.1".as_ptr(), libc::RTLD_NOW);
         if x11.is_null() || saver.is_null() {
            log::info!("idle time: libX11 or libXss is missing");
            return None;
         }
         let open = libc::dlsym(x11, c"XOpenDisplay".as_ptr());
         let root = libc::dlsym(x11, c"XDefaultRootWindow".as_ptr());
         let close = libc::dlsym(x11, c"XCloseDisplay".as_ptr());
         let present = libc::dlsym(saver, c"XScreenSaverQueryExtension".as_ptr());
         let alloc = libc::dlsym(saver, c"XScreenSaverAllocInfo".as_ptr());
         let query = libc::dlsym(saver, c"XScreenSaverQueryInfo".as_ptr());
         if [open, root, close, present, alloc, query]
            .iter()
            .any(|found| found.is_null())
         {
            return None;
         }
         let open: unsafe extern "C" fn(*const c_char) -> Display = std::mem::transmute(open);
         let root: unsafe extern "C" fn(Display) -> c_ulong = std::mem::transmute(root);
         let close: unsafe extern "C" fn(Display) -> c_int = std::mem::transmute(close);
         let present: unsafe extern "C" fn(Display, *mut c_int, *mut c_int) -> c_int =
            std::mem::transmute(present);
         let alloc: unsafe extern "C" fn() -> *mut SaverInfo = std::mem::transmute(alloc);
         let query = std::mem::transmute::<
            *mut c_void,
            unsafe extern "C" fn(Display, c_ulong, *mut SaverInfo) -> c_int,
         >(query);
         let display = open(ptr::null());
         if display.is_null() {
            return None;
         }
         let (mut event, mut error) = (0, 0);
         let info = if present(display, &raw mut event, &raw mut error) == 0 {
            ptr::null_mut()
         } else {
            alloc()
         };
         if info.is_null() {
            close(display);
            return None;
         }
         Some(Self {
            display,
            root: root(display),
            info,
            query,
         })
      }
   }

   fn idle(&self) -> Option<u64> {
      unsafe { ((self.query)(self.display, self.root, self.info) != 0).then(|| (*self.info).idle) }
   }
}
