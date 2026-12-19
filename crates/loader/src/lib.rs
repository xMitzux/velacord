#[cfg(windows)]
#[path = "../../inject/src/channel.rs"]
mod channel;
#[cfg(target_os = "android")] mod faults;

use std::{
   env,
   panic::{
      self,
      AssertUnwindSafe,
   },
   path::PathBuf,
};

use phoenix_runtime::{
   Error,
   Plugin,
   Started,
   console::Tee,
};

#[cfg(unix)]
#[used]
#[cfg_attr(not(target_vendor = "apple"), unsafe(link_section = ".init_array"))]
#[cfg_attr(
   target_vendor = "apple",
   unsafe(link_section = "__DATA,__mod_init_func")
)]
static CONSTRUCTOR: extern "C" fn() = init;

#[cfg(windows)]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(
   module: *mut std::ffi::c_void,
   reason: u32,
   _reserved: *mut std::ffi::c_void,
) -> i32 {
   const DLL_PROCESS_ATTACH: u32 = 1;

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn DisableThreadLibraryCalls(module: *mut std::ffi::c_void) -> i32;
      fn GetCurrentThread() -> *mut std::ffi::c_void;
      fn QueueUserAPC(
         function: unsafe extern "system" fn(usize),
         thread: *mut std::ffi::c_void,
         data: usize,
      ) -> u32;
   }

   unsafe extern "system" fn hook(_: usize) {
      desktop();
   }

   if reason == DLL_PROCESS_ATTACH {
      unsafe { DisableThreadLibraryCalls(module) };
      if unsafe { QueueUserAPC(hook, GetCurrentThread(), 0) } == 0 {
         logging();
         log::error!(
            "phoenix could not queue its hooks: {}",
            std::io::Error::last_os_error()
         );
      }
   }
   1
}

#[cfg(unix)]
extern "C" fn init() {
   #[cfg(target_os = "linux")]
   if linux::claim() {
      desktop();
   }
   #[cfg(target_os = "macos")]
   if macos::claim() {
      desktop();
   }
   #[cfg(target_os = "ios")]
   {
      logging();
      ios::start_with_phoenix();
   }
   #[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "linux")))]
   {
      logging();
      phoenix_runtime::native::load_early(&home());
      run();
   }
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn desktop() {
   logging();
   #[cfg(windows)]
   windows::name_timezone();
   #[cfg(windows)]
   windows::record_crashes(&home());
   #[cfg(target_os = "linux")]
   linux::name_timezone();
   if env::var_os("VELACORD_GATE_ONLY").is_some() {
      let gate_only = || phoenix_runtime_desktop::open_gate_only(&home());
      match panic::catch_unwind(AssertUnwindSafe(gate_only)) {
         Ok(Ok(())) => log::info!("VELACORD_GATE_ONLY: only the access gate is open"),
         Ok(Err(err)) => log::error!("phoenix could not open the access gate: {err}"),
         Err(_) => log::error!("phoenix panicked while opening the access gate"),
      }
      return;
   }
   let started = std::time::Instant::now();
   match panic::catch_unwind(AssertUnwindSafe(|| {
      phoenix_runtime_desktop::prepare(&home())
   })) {
      Ok(Ok(())) => {},
      Ok(Err(err)) => log::error!("phoenix could not hook Discord: {err}"),
      Err(_) => log::error!("phoenix panicked while hooking Discord"),
   }
   phoenix_runtime::native::load_early(&home());
   log::info!("hooked Discord in {:?}", started.elapsed());
   let _ = std::thread::Builder::new()
      .name("velacord-init".to_owned())
      .spawn(run);
}

fn run() {
   match panic::catch_unwind(AssertUnwindSafe(|| {
      #[cfg(windows)]
      windows::settled_home();
      let home = home();
      #[cfg(target_os = "android")]
      let plugins = unix::read_bundle(&home).map_err(|err| Error::PluginSetup(err.to_string()))?;
      #[cfg(all(unix, not(target_os = "android")))]
      let plugins = unix::read_bundle(&home).unwrap_or_else(|err| {
         log::error!("plugin bundle: {err}");
         Vec::new()
      });
      #[cfg(not(unix))]
      let plugins = Vec::new();
      start(home, plugins)
   })) {
      Ok(Ok(started)) => {
         log::info!(
            "phoenix started on {} ({}), plugins: {:?}",
            started.target,
            started
               .build
               .map_or_else(|| "no build ID".to_owned(), |id| id.to_string()),
            started.plugins,
         );
      },
      Ok(Err(err)) => log::error!("phoenix did not start: {err}"),
      Err(_) => log::error!("phoenix panicked while starting"),
   }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn start(home: PathBuf, bundled: Vec<Plugin>) -> Result<Started, Error> {
   phoenix_runtime_mobile::start(home, bundled)
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn start(home: PathBuf, bundled: Vec<Plugin>) -> Result<Started, Error> {
   phoenix_runtime_desktop::start(home, bundled)
}

#[cfg(not(any(
   target_os = "android",
   target_os = "ios",
   target_os = "macos",
   windows,
   target_os = "linux"
)))]
fn start(_home: PathBuf, _bundled: Vec<Plugin>) -> Result<Started, Error> {
   Err(Error::NoTarget)
}

fn home() -> PathBuf {
   if let Some(home) = env::var_os("PHOENIX_HOME") {
      return PathBuf::from(home);
   }
   #[cfg(target_os = "ios")]
   {
      env::var_os("HOME")
         .map_or_else(env::temp_dir, PathBuf::from)
         .join("Library/Application Support/phoenix")
   }
   #[cfg(target_os = "linux")]
   {
      let data = env::var_os("LIBDISCORD_DATA_DIR").map_or_else(
         || {
            env::var_os("XDG_DATA_HOME")
               .filter(|dir| !dir.is_empty())
               .map(PathBuf::from)
               .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
               .unwrap_or_else(env::temp_dir)
               .join("discord-phoenix")
         },
         PathBuf::from,
      );
      data.join("velacord")
   }
   #[cfg(target_os = "macos")]
   {
      let data = env::var_os("LIBDISCORD_DATA_DIR").map_or_else(
         || {
            env::var_os("HOME")
               .map_or_else(env::temp_dir, PathBuf::from)
               .join("Library/Application Support/libdiscord")
         },
         PathBuf::from,
      );
      data.join("velacord")
   }
   #[cfg(all(
      unix,
      not(any(target_os = "ios", target_os = "macos", target_os = "linux"))
   ))]
   {
      let package = std::fs::read("/proc/self/cmdline")
         .ok()
         .and_then(|cmdline| {
            let name = cmdline.split(|byte| *byte == 0).next()?.to_vec();
            String::from_utf8(name).ok()
         })
         .map_or_default(|name| name.split(':').next().unwrap_or_default().to_owned());
      let user = unsafe { libc::getuid() } / 100_000;
      let lib_path = unix::library_path().and_then(|path| path.to_str().ok());
      android_files_dir(&package, user, lib_path).join("phoenix")
   }
   #[cfg(windows)]
   {
      env::current_exe()
         .ok()
         .and_then(|exe| channel::data_dir(exe.parent()?))
         .unwrap_or_else(|| {
            env::var_os("LOCALAPPDATA")
               .filter(|dir| !dir.is_empty())
               .map_or_else(env::temp_dir, PathBuf::from)
               .join("DiscordPhoenix")
         })
         .join("velacord")
   }
}

#[cfg(unix)]
mod unix {
   use std::{
      collections::BTreeMap,
      ffi::{
         CStr,
         c_void,
      },
      fs::{
         self,
         File,
      },
      io::{
         ErrorKind,
         Read,
      },
      path::Path,
   };

   use base64::{
      Engine,
      prelude::BASE64_STANDARD,
   };
   use misstep::ResultExt;
   use phoenix_runtime::{
      Code,
      Plugin,
   };
   use phoenix_sigs::{
      PLUGIN_BUNDLE,
      WASM_SUFFIX,
   };
   use zip::{
      ZipArchive,
      result::ZipError,
   };

   pub fn library_path() -> Option<&'static CStr> {
      let mut info = libc::Dl_info {
         dli_fname: std::ptr::null(),
         dli_fbase: std::ptr::null_mut(),
         dli_sname: std::ptr::null(),
         dli_saddr: std::ptr::null_mut(),
      };
      if unsafe { libc::dladdr(super::init as *const c_void, &raw mut info) } == 0
         || info.dli_fname.is_null()
      {
         return None;
      }
      Some(unsafe { CStr::from_ptr(info.dli_fname) })
   }

   pub fn read_bundle(home: &Path) -> misstep::Result<Vec<Plugin>> {
      #[cfg(not(target_os = "android"))]
      let _ = home;
      let Some(path) = library_path() else {
         return Ok(Vec::new());
      };
      let path = path.to_str()?;

      let bytes = if let Some((apk, inner)) = path.split_once("!/") {
         let dir = inner.rsplit_once('/').map_or("", |(dir, _)| dir);
         let mut archive =
            ZipArchive::new(File::open(apk).with_context(|| format!("opening {apk}"))?)?;
         let mut entry = match archive.by_name(&format!("{dir}/{PLUGIN_BUNDLE}")) {
            Ok(entry) => entry,
            Err(ZipError::FileNotFound) => return Ok(Vec::new()),
            Err(err) => return Err(err.into()),
         };
         let mut bytes = Vec::new();
         entry.read_to_end(&mut bytes)?;
         bytes
      } else {
         match fs::read(Path::new(path).with_file_name(PLUGIN_BUNDLE)) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err.into()),
         }
      };
      #[cfg(target_os = "android")]
      if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'[') {
         let selected = serde_json::from_slice(&bytes)?;
         phoenix_runtime::initial_plugins::prepare(home, selected, Vec::new())?;
         return Ok(Vec::new());
      }
      let sources = serde_json::from_slice::<BTreeMap<String, String>>(&bytes)?;
      let plugins = sources
         .into_iter()
         .map(|(key, text)| {
            Ok(match key.strip_suffix(WASM_SUFFIX) {
               Some(name) => {
                  Plugin {
                     name: name.to_owned(),
                     code: Code::Wasm(BASE64_STANDARD.decode(text).context(key)?),
                  }
               },
               None => {
                  Plugin {
                     name: key,
                     code: Code::Js(text),
                  }
               },
            })
         })
         .collect::<misstep::Result<Vec<_>>>()?;
      #[cfg(target_os = "android")]
      {
         phoenix_runtime::initial_plugins::prepare(home, Vec::new(), plugins)?;
         Ok(Vec::new())
      }
      #[cfg(not(target_os = "android"))]
      Ok(plugins)
   }
}

#[cfg(windows)]
mod windows {
   use std::{
      env,
      ffi::c_void,
      fmt::Write as _,
      path::{
         Path,
         PathBuf,
      },
      sync::{
         OnceLock,
         atomic::{
            AtomicUsize,
            Ordering,
         },
      },
      time::{
         Duration,
         Instant,
         SystemTime,
      },
   };

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn AddVectoredExceptionHandler(first: u32, handler: unsafe extern "system" fn(*mut c_void) -> i32) -> *mut c_void;
      fn GetModuleHandleW(name: *const u16) -> *mut c_void;
      fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut *mut c_void) -> i32;
      fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
   }

   static CRASH_FILE: OnceLock<PathBuf> = OnceLock::new();
   static MOVED_CRASH_FILE: OnceLock<PathBuf> = OnceLock::new();
   static LOADED: OnceLock<SystemTime> = OnceLock::new();
   static SEEN: AtomicUsize = AtomicUsize::new(0);

   fn image(base: *mut c_void) -> (usize, usize) {
      if base.is_null() {
         return (0, 0);
      }
      let start = base as usize;
      let size = unsafe {
         let nt = start + (*((start + 0x3C) as *const u32)) as usize;
         *((nt + 0x50) as *const u32) as usize
      };
      (start, start + size)
   }

   const MOVE_WAIT: Duration = Duration::from_secs(15);

   pub fn settled_home() {
      if env::var_os("PHOENIX_HOME").is_some() {
         return;
      }
      let Some(moved) = env::current_exe()
         .ok()
         .and_then(|exe| crate::channel::moved_data_dir(crate::channel::root(exe.parent()?)?))
      else {
         return;
      };
      let root = moved.parent().zip(moved.file_name()).and_then(|(parent, name)| {
         let name = name.to_str()?.strip_suffix("-PhoenixData")?;
         Some(parent.join(name))
      });
      if !moved.is_dir() && moves_data() {
         let old_log = root.as_ref().map(|root| root.join("phoenix").join("logs").join("discord-desktop.log"));
         let deadline = Instant::now() + MOVE_WAIT;
         while !moved.is_dir() && !old_log.as_deref().is_some_and(written_this_session) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
         }
         log::info!("data folder: {} is there: {}", moved.display(), moved.is_dir());
      }
      if let Some(root) = root {
         adopt_left_behind(&root.join("phoenix").join("velacord"), &super::home());
      }
      let _ = MOVED_CRASH_FILE.set(super::home().join("last-crash.txt"));
   }

   const LEFT_IN_PLACE: [&str; 7] = [
      "debug-shell-token",
      "locators.json",
      "last-crash.txt",
      "unclean-starts",
      "cache",
      "dev",
      "velacord.log",
   ];

   fn has_plugins(home: &Path) -> bool {
      std::fs::read_dir(home.join("plugins")).is_ok_and(|entries| {
         entries.flatten().any(|entry| {
            entry
               .path()
               .extension()
               .is_some_and(|ext| ext == "wasm" || ext == "js")
         })
      })
   }

   const ADOPTED_MARK: &str = "took-old-folder";

   const CHOICES: &str = "plugins.json";

   fn adopt_left_behind(old: &Path, home: &Path) {
      if old == home || home.join(ADOPTED_MARK).exists() || !has_plugins(old) {
         return;
      }
      let copied = match copy_missing(old, home, true) {
         Ok(copied) => copied,
         Err(err) => {
            log::warn!("data folder: couldn't take the plugins from {}: {err}", old.display());
            return;
         },
      };
      if let Err(err) = merge_choices(&old.join(CHOICES), &home.join(CHOICES)) {
         log::warn!("data folder: couldn't add the plugin choices from {}: {err}", old.display());
         return;
      }
      if let Err(err) = std::fs::write(home.join(ADOPTED_MARK), old.display().to_string()) {
         log::warn!("data folder: {ADOPTED_MARK}: {err}");
      }
      log::info!(
         "data folder: took {copied} missing files from {} after Discord moved its data",
         old.display()
      );
   }

   fn copy_missing(from: &Path, to: &Path, top: bool) -> std::io::Result<usize> {
      std::fs::create_dir_all(to)?;
      let mut copied = 0;
      for entry in std::fs::read_dir(from)? {
         let entry = entry?;
         let name = entry.file_name();
         if top
            && name
               .to_str()
               .is_some_and(|name| name == CHOICES || name == ADOPTED_MARK || LEFT_IN_PLACE.contains(&name))
         {
            continue;
         }
         let target = to.join(&name);
         let kind = entry.file_type()?;
         if kind.is_dir() {
            copied += copy_missing(&entry.path(), &target, false)?;
         } else if kind.is_file() && !target.exists() {
            std::fs::copy(entry.path(), &target)?;
            copied += 1;
         }
      }
      Ok(copied)
   }

   fn merge_choices(old: &Path, home: &Path) -> Result<(), String> {
      let Ok(old_text) = std::fs::read_to_string(old) else {
         return Ok(());
      };
      let old_choices: serde_json::Value =
         serde_json::from_str(&old_text).map_err(|err| format!("{}: {err}", old.display()))?;
      let merged = match std::fs::read_to_string(home) {
         Ok(text) => {
            let mut choices: serde_json::Value =
               serde_json::from_str(&text).map_err(|err| format!("{}: {err}", home.display()))?;
            add_old_choices(&mut choices, &old_choices);
            choices
         },
         Err(_) => old_choices,
      };
      let text = serde_json::to_string(&merged).map_err(|err| err.to_string())?;
      std::fs::write(home, text).map_err(|err| format!("{}: {err}", home.display()))
   }

   fn add_old_choices(choices: &mut serde_json::Value, old: &serde_json::Value) {
      let (Some(choices), Some(old)) = (choices.as_object_mut(), old.as_object()) else {
         return;
      };
      let listed = |choices: &serde_json::Map<String, serde_json::Value>, key: &str| -> Vec<serde_json::Value> {
         choices.get(key).and_then(|list| list.as_array()).cloned().unwrap_or_default()
      };
      let enabled = listed(choices, "enabled");
      let disabled = listed(choices, "disabled");
      for (key, other) in [("enabled", &disabled), ("disabled", &enabled)] {
         let mut list = listed(choices, key);
         for name in listed(old, key) {
            if !list.contains(&name) && !other.contains(&name) {
               list.push(name);
            }
         }
         choices.insert(key.to_owned(), serde_json::Value::Array(list));
      }
      if let Some(old_settings) = old.get("settings").and_then(|settings| settings.as_object()) {
         let settings = choices
            .entry("settings")
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
         if let Some(settings) = settings.as_object_mut() {
            for (plugin, value) in old_settings {
               settings.entry(plugin.clone()).or_insert_with(|| value.clone());
            }
         }
      }
      for (key, value) in old {
         choices.entry(key.clone()).or_insert_with(|| value.clone());
      }
   }

   #[cfg(test)]
   mod adopt_tests {
      use super::*;

      fn fresh(name: &str) -> PathBuf {
         let dir = env::temp_dir().join(format!("velacord-adopt-{name}-{}", std::process::id()));
         let _ = std::fs::remove_dir_all(&dir);
         dir
      }

      fn json(path: &Path) -> serde_json::Value {
         serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
      }

      #[test]
      fn plugins_left_behind_come_along_when_the_new_home_has_none() {
         let base = fresh("move");
         let old = base.join("Discord/phoenix/velacord");
         let home = base.join("Discord-PhoenixData/velacord");
         std::fs::create_dir_all(old.join("plugins")).unwrap();
         std::fs::create_dir_all(old.join("storage/notes.files")).unwrap();
         std::fs::write(old.join("plugins/notes.wasm"), b"wasm").unwrap();
         std::fs::write(old.join(CHOICES), br#"{"enabled":["notes"],"disabled":[],"settings":{}}"#).unwrap();
         std::fs::write(old.join("storage/notes.files/a.txt"), b"a").unwrap();
         std::fs::write(old.join("debug-shell-token"), b"secret").unwrap();
         std::fs::create_dir_all(home.join("plugins")).unwrap();
         adopt_left_behind(&old, &home);
         assert_eq!(std::fs::read(home.join("plugins/notes.wasm")).unwrap(), b"wasm");
         assert_eq!(json(&home.join(CHOICES))["enabled"], serde_json::json!(["notes"]));
         assert_eq!(std::fs::read(home.join("storage/notes.files/a.txt")).unwrap(), b"a");
         assert!(!home.join("debug-shell-token").exists());
         assert!(old.join("plugins/notes.wasm").is_file());
         std::fs::remove_dir_all(base).unwrap();
      }

      #[test]
      fn plugins_installed_after_the_move_stay_and_the_old_ones_join_them() {
         let base = fresh("merge");
         let old = base.join("old");
         let home = base.join("home");
         std::fs::create_dir_all(old.join("plugins")).unwrap();
         std::fs::create_dir_all(home.join("plugins")).unwrap();
         std::fs::write(old.join("plugins/a.wasm"), b"old a").unwrap();
         std::fs::write(old.join("plugins/b.wasm"), b"old b").unwrap();
         std::fs::write(home.join("plugins/b.wasm"), b"new b").unwrap();
         std::fs::write(
            old.join(CHOICES),
            br#"{"enabled":["a","b","c"],"disabled":["d"],"settings":{"a":{"x":1},"b":{"x":1}}}"#,
         )
         .unwrap();
         std::fs::write(home.join(CHOICES), br#"{"enabled":["b"],"disabled":["c"],"settings":{"b":{"x":2}}}"#)
            .unwrap();
         adopt_left_behind(&old, &home);
         assert_eq!(std::fs::read(home.join("plugins/a.wasm")).unwrap(), b"old a");
         assert_eq!(std::fs::read(home.join("plugins/b.wasm")).unwrap(), b"new b");
         let choices = json(&home.join(CHOICES));
         assert_eq!(choices["enabled"], serde_json::json!(["b", "a"]));
         assert_eq!(choices["disabled"], serde_json::json!(["c", "d"]));
         assert_eq!(choices["settings"]["a"]["x"], 1);
         assert_eq!(choices["settings"]["b"]["x"], 2);
         std::fs::remove_dir_all(base).unwrap();
      }

      #[test]
      fn it_happens_only_once() {
         let base = fresh("once");
         let old = base.join("old");
         let home = base.join("home");
         std::fs::create_dir_all(old.join("plugins")).unwrap();
         std::fs::write(old.join("plugins/a.wasm"), b"a").unwrap();
         adopt_left_behind(&old, &home);
         std::fs::remove_file(home.join("plugins/a.wasm")).unwrap();
         adopt_left_behind(&old, &home);
         assert!(!home.join("plugins/a.wasm").exists(), "an uninstalled plugin stays gone");
         std::fs::remove_dir_all(base).unwrap();
      }
   }

   fn written_this_session(file: &Path) -> bool {
      let Some(&loaded) = LOADED.get() else {
         return false;
      };
      std::fs::metadata(file)
         .and_then(|meta| meta.modified())
         .is_ok_and(|modified| modified >= loaded)
   }

   fn moves_data() -> bool {
      const NAME: &[u8] = b"-PhoenixData";
      phoenix_runtime::target().is_ok_and(|image| !image.find_bytes(NAME).is_empty())
   }

   fn own_image() -> (usize, usize) {
      const FROM_ADDRESS: u32 = 0x4;
      const UNCHANGED_REFCOUNT: u32 = 0x2;
      let mut module = std::ptr::null_mut();
      let found = unsafe {
         GetModuleHandleExW(FROM_ADDRESS | UNCHANGED_REFCOUNT, own_image as *const u16, &raw mut module)
      };
      if found == 0 { (0, 0) } else { image(module) }
   }

   unsafe extern "system" fn on_exception(pointers: *mut c_void) -> i32 {
      const ACCESS_VIOLATION: u32 = 0xC000_0005;
      const KEEP_SEARCHING: i32 = 0;
      let record = unsafe { *(pointers as *const *const u8) };
      let context = unsafe { *((pointers as *const *const u8).add(1)) };
      if record.is_null() || context.is_null() {
         return KEEP_SEARCHING;
      }
      let code = unsafe { *(record as *const u32) };
      if code != ACCESS_VIOLATION {
         return KEEP_SEARCHING;
      }
      let rip = unsafe { *(context.add(0xF8) as *const usize) };
      let rsp = unsafe { *(context.add(0x98) as *const usize) };
      let discord = image(unsafe { GetModuleHandleW(std::ptr::null()) });
      let own = own_image();
      let name = |address: usize| {
         if (discord.0..discord.1).contains(&address) {
            format!("discord+{:#x}", address - discord.0)
         } else if (own.0..own.1).contains(&address) {
            format!("phoenix+{:#x}", address - own.0)
         } else {
            format!("{address:#x}")
         }
      };
      let count = SEEN.fetch_add(1, Ordering::AcqRel) + 1;
      let mut text = format!("access violation {count} at {}\nstack:\n", name(rip));
      let (mut low, mut high) = (0usize, 0usize);
      unsafe { GetCurrentThreadStackLimits(&raw mut low, &raw mut high) };
      let mut at = rsp;
      let mut found = 0;
      while at + 8 <= high && at < rsp + 0x10000 && found < 60 {
         let value = unsafe { *(at as *const usize) };
         if (own.0..own.1).contains(&value) || (discord.0..discord.1).contains(&value) {
            let _ = writeln!(text, "  sp+{:#x} {}", at - rsp, name(value));
            found += 1;
         }
         at += 8;
      }
      if let Some(path) = MOVED_CRASH_FILE.get().or_else(|| CRASH_FILE.get()) {
         let _ = std::fs::write(path, text);
      }
      KEEP_SEARCHING
   }

   pub fn record_crashes(home: &Path) {
      let _ = LOADED.set(SystemTime::now());
      let _ = CRASH_FILE.set(home.join("last-crash.txt"));
      unsafe { AddVectoredExceptionHandler(1, on_exception) };
   }

   #[repr(C)]
   struct ZoneInfo {
      bias:          i32,
      standard_name: [u16; 32],
      standard_date: [u16; 8],
      standard_bias: i32,
      daylight_name: [u16; 32],
      daylight_date: [u16; 8],
      daylight_bias: i32,
      key_name:      [u16; 128],
      dst_disabled:  u8,
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetDynamicTimeZoneInformation(info: *mut ZoneInfo) -> u32;
   }

   const UNNAMED: &[(&str, &str)] = &[
      ("Alberta Standard Time", "America/Edmonton"),
      ("British Columbia Standard Time", "America/Vancouver"),
      ("Kamchatka Standard Time", "Asia/Kamchatka"),
      ("Manitoba Standard Time", "America/Winnipeg"),
      ("Mid-Atlantic Standard Time", "Etc/GMT+2"),
   ];

   pub fn name_timezone() {
      const INVALID: u32 = u32::MAX;
      if env::var_os("TZ").is_some() {
         return;
      }
      let mut info = std::mem::MaybeUninit::<ZoneInfo>::zeroed();
      if unsafe { GetDynamicTimeZoneInformation(info.as_mut_ptr()) } == INVALID {
         log::warn!("timezone: {}", std::io::Error::last_os_error());
         return;
      }
      let key = unsafe { info.assume_init() }.key_name;
      let len = key.iter().position(|&unit| unit == 0).unwrap_or(key.len());
      let key = String::from_utf16_lossy(&key[..len]);
      let Some(&(_, name)) = UNNAMED.iter().find(|(windows, _)| *windows == key) else {
         return;
      };
      unsafe { env::set_var("TZ", name) };
      log::info!("timezone: {key} is {name}");
   }
}

#[cfg(target_os = "linux")]
mod linux {
   use std::{
      env,
      ffi::OsStr,
      os::unix::ffi::OsStrExt,
      path::Path,
   };

   pub fn claim() -> bool {
      let client = std::fs::read_link("/proc/self/exe").is_ok_and(|exe| {
         phoenix_sigs::CLIENTS
            .iter()
            .any(|name| exe.file_name() == Some(OsStr::new(name)))
      });
      if client && let Some(path) = super::unix::library_path() {
         unpreload(Path::new(OsStr::from_bytes(path.to_bytes())));
      }
      client
   }

   pub fn name_timezone() {
      const LOCALTIME: &str = "/etc/localtime";
      const ZONEINFO: &str = "zoneinfo/";
      if env::var_os("TZ").is_some()
         || std::fs::read_link(LOCALTIME)
            .is_ok_and(|target| target.to_string_lossy().contains(ZONEINFO))
      {
         return;
      }
      let resolved = match std::fs::canonicalize(LOCALTIME) {
         Ok(resolved) => resolved,
         Err(err) => {
            log::warn!("timezone: {LOCALTIME}: {err}");
            return;
         },
      };
      let resolved = resolved.to_string_lossy();
      let Some(name) = resolved
         .rfind(ZONEINFO)
         .map(|at| &resolved[at + ZONEINFO.len()..])
         .filter(|name| !name.is_empty())
      else {
         log::warn!("timezone: {LOCALTIME} resolves to {resolved}, which names no zone");
         return;
      };
      unsafe { env::set_var("TZ", name) };
      log::info!("timezone: {name}");
   }

   fn unpreload(ours: &Path) {
      let Some(preload) = env::var_os("LD_PRELOAD") else {
         return;
      };
      let kept = preload
         .as_bytes()
         .split(|byte| matches!(byte, b':' | b' '))
         .filter(|entry| {
            !entry.is_empty() && Path::new(OsStr::from_bytes(entry)).file_name() != ours.file_name()
         })
         .collect::<Vec<_>>()
         .join(&b':');
      unsafe {
         if kept.is_empty() {
            env::remove_var("LD_PRELOAD");
         } else {
            env::set_var("LD_PRELOAD", OsStr::from_bytes(&kept));
         }
      }
   }
}

#[cfg(target_os = "macos")]
mod macos {
   use std::{
      env,
      ffi::OsStr,
      os::unix::ffi::OsStrExt,
      path::Path,
   };

   pub fn claim() -> bool {
      let client = env::current_exe().is_ok_and(|exe| {
         phoenix_sigs::CLIENTS
            .iter()
            .any(|name| exe.file_name() == Some(OsStr::new(name)))
            && exe
               .parent()
               .is_some_and(|dir| dir.ends_with("Contents/MacOS"))
      });
      let last_image = env::var_os(phoenix_sigs::MACOS_REEXEC).is_some()
         || env::var_os(phoenix_sigs::MACOS_MALLOC).is_some();
      if !client || !last_image {
         return false;
      }
      if let Some(path) = super::unix::library_path() {
         uninsert(Path::new(OsStr::from_bytes(path.to_bytes())));
      }
      true
   }

   fn uninsert(ours: &Path) {
      let Some(inserted) = env::var_os("DYLD_INSERT_LIBRARIES") else {
         return;
      };
      let kept = inserted
         .as_bytes()
         .split(|&byte| byte == b':')
         .filter(|entry| {
            !entry.is_empty() && Path::new(OsStr::from_bytes(entry)).file_name() != ours.file_name()
         })
         .collect::<Vec<_>>()
         .join(&b':');
      unsafe {
         if kept.is_empty() {
            env::remove_var("DYLD_INSERT_LIBRARIES");
         } else {
            env::set_var("DYLD_INSERT_LIBRARIES", OsStr::from_bytes(&kept));
         }
      }
   }
}

#[cfg(target_os = "ios")]
mod ios {
   use std::{
      ffi::{
         CStr,
         c_void,
      },
      sync::atomic::{
         AtomicBool,
         Ordering,
      },
   };

   unsafe extern "C" {
      fn _dyld_register_func_for_add_image(added: extern "C" fn(*const c_void, isize));
   }

   static STARTED: AtomicBool = AtomicBool::new(false);

   pub fn start_with_phoenix() {
      unsafe { _dyld_register_func_for_add_image(added) };
   }

   extern "C" fn added(header: *const c_void, _slide: isize) {
      let mut info = libc::Dl_info {
         dli_fname: std::ptr::null(),
         dli_fbase: std::ptr::null_mut(),
         dli_sname: std::ptr::null(),
         dli_saddr: std::ptr::null_mut(),
      };
      if unsafe { libc::dladdr(header, &raw mut info) } == 0 || info.dli_fname.is_null() {
         return;
      }
      let path = unsafe { CStr::from_ptr(info.dli_fname) };
      if !path.to_bytes().ends_with(b"/PhoenixFatClient") || STARTED.swap(true, Ordering::AcqRel) {
         return;
      }
      if let Err(err) = std::thread::Builder::new()
         .name("phoenix-start".to_owned())
         .spawn(super::run)
      {
         log::error!("phoenix could not start a thread: {err}");
      }
   }
}

#[cfg(target_vendor = "apple")]
fn logging() {
   struct Syslog;

   impl log::Log for Syslog {
      fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
         metadata.level() <= log::Level::Info
      }

      fn log(&self, record: &log::Record<'_>) {
         if !self.enabled(record.metadata()) {
            return;
         }
         let priority = match record.level() {
            log::Level::Error => libc::LOG_ERR,
            log::Level::Warn => libc::LOG_WARNING,
            _ => libc::LOG_NOTICE,
         };
         let line = format!("phoenix: {}", record.args()).replace('\0', " ");
         let Ok(line) = std::ffi::CString::new(line) else {
            return;
         };
         unsafe { libc::syslog(priority, c"%s".as_ptr(), line.as_ptr()) };
      }

      fn flush(&self) {}
   }

   if log::set_logger(&Tee(Syslog)).is_ok() {
      log::set_max_level(log::LevelFilter::Info);
   }
   std::panic::set_hook(Box::new(|info| log::error!("{info}")));
}

#[cfg(target_os = "android")]
fn logging() {
   let config = android_logger::Config::default()
      .with_tag("phoenix")
      .with_max_level(log::LevelFilter::Info);
   let logger = Tee(android_logger::AndroidLogger::new(config));
   if log::set_logger(Box::leak(Box::new(logger))).is_ok() {
      log::set_max_level(log::LevelFilter::Info);
   }
   std::panic::set_hook(Box::new(|info| log::error!("{info}")));
   faults::install();
}

#[cfg(not(any(target_os = "android", target_vendor = "apple")))]
fn logging() {
   use std::io::Write as _;

   struct Stderr;

   impl log::Log for Stderr {
      fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
         metadata.level() <= log::Level::Info
      }

      fn log(&self, record: &log::Record<'_>) {
         if self.enabled(record.metadata()) {
            let _ = writeln!(
               std::io::stderr(),
               "[phoenix {}] {}",
               record.level(),
               record.args()
            );
         }
      }

      fn flush(&self) {}
   }

   if log::set_logger(&Tee(Stderr)).is_ok() {
      log::set_max_level(log::LevelFilter::Info);
   }
}

#[cfg(all(
   unix,
   not(any(target_os = "ios", target_os = "linux", target_os = "macos"))
))]
fn android_files_dir(package: &str, user: u32, lib_path: Option<&str>) -> PathBuf {
   android_files_dir_with(package, user, lib_path, std::path::Path::is_dir)
}

#[cfg(any(
   test,
   all(
      unix,
      not(any(target_os = "ios", target_os = "linux", target_os = "macos"))
   )
))]
fn android_files_dir_with(
   package: &str,
   user: u32,
   lib_path: Option<&str>,
   is_dir: impl Fn(&std::path::Path) -> bool,
) -> PathBuf {
   if let Some(uuid) = lib_path
      .and_then(|path| path.strip_prefix("/mnt/expand/"))
      .and_then(|rest| rest.split('/').next())
      .filter(|uuid| !uuid.is_empty() && *uuid != "." && *uuid != "..")
   {
      let data = PathBuf::from(format!("/mnt/expand/{uuid}/user/{user}/{package}"));
      if is_dir(&data) {
         return data.join("files");
      }
   }
   if user != 0 {
      let data = PathBuf::from(format!("/data/user/{user}/{package}"));
      if is_dir(&data) {
         return data.join("files");
      }
   }
   PathBuf::from(format!("/data/data/{package}/files"))
}

#[cfg(test)]
mod tests {
   use std::path::{
      Path,
      PathBuf,
   };

   use super::android_files_dir_with;

   #[test]
   fn resolves_adopted_sd_card_and_work_profile_paths() {
      let sd_lib = Some("/mnt/expand/abc-123/app/~~hash/com.discord.phoenix-1/lib/arm64/libplm.so");
      let sd = android_files_dir_with("com.discord.phoenix", 0, sd_lib, |path| {
         path == Path::new("/mnt/expand/abc-123/user/0/com.discord.phoenix")
      });
      assert_eq!(
         sd,
         PathBuf::from("/mnt/expand/abc-123/user/0/com.discord.phoenix/files")
      );

      let work = android_files_dir_with("com.discord.phoenix", 10, None, |path| {
         path == Path::new("/data/user/10/com.discord.phoenix")
      });
      assert_eq!(
         work,
         PathBuf::from("/data/user/10/com.discord.phoenix/files")
      );

      let internal = android_files_dir_with("com.discord.phoenix", 0, None, |_| false);
      assert_eq!(
         internal,
         PathBuf::from("/data/data/com.discord.phoenix/files")
      );
   }
}
