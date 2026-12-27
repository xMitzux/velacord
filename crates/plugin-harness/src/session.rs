use std::{
   collections::BTreeSet,
   env,
   ffi::{
      CStr,
      c_void,
   },
   fs,
   path::{
      Path,
      PathBuf,
   },
   time::Duration,
};

use phoenix_runtime::{
   Plugin,
   PluginState,
   wasm::session::settle,
};
use phoenix_sigs::registry::{
   GatewayEntry,
   GatewayRegistry,
};

use crate::recorder::{
   ACCOUNT,
   Host,
   RECORDER,
};

type Events = unsafe extern "C" fn(*const u8, usize) -> *const usize;
type Receive = unsafe extern "C" fn(*const u8, usize) -> bool;
type Taken = unsafe extern "C" fn(*mut u8, usize) -> usize;

const RECORD: usize = 3;

const SETTLE: Duration = Duration::from_secs(10);

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("{name} is not set. It names {what}")]
   Unset {
      name: &'static str,
      what: &'static str,
   },
   #[error("{path}: {source}")]
   Io {
      path:   PathBuf,
      #[source]
      source: std::io::Error,
   },
   #[error("{path}: {message}")]
   StandIn { path: PathBuf, message: String },
   #[error("{0}")]
   Calls(String),
   #[error("the runtime did not start: {0}")]
   Start(String),
   #[error("the plugin was still running after {SETTLE:?}")]
   Busy,
   #[error("the runtime did not list the plugin")]
   Unlisted,
}

pub struct Paths {
   pub stand_in: PathBuf,
   pub events:   PathBuf,
   pub plugins:  PathBuf,
}

impl Paths {
   pub fn from_env(host: Host) -> Result<Self, Error> {
      let read = |name, what| {
         env::var_os(name)
            .map(PathBuf::from)
            .ok_or(Error::Unset { name, what })
      };
      Ok(Self {
         stand_in: read("VELACORD_STAND_IN", "a release build of libstand_in.so")?,
         events:   Self::events()?.join(format!("{host}.events")),
         plugins:  read("VELACORD_PLUGINS", "the folder of built .wasm plugins")?,
      })
   }

   fn events() -> Result<PathBuf, Error> {
      env::var_os("VELACORD_EVENTS")
         .map(PathBuf::from)
         .ok_or(Error::Unset {
            name: "VELACORD_EVENTS",
            what: "a folder of <host>.events, each the output of `sigscan <Discord binary> events`",
         })
   }

   pub fn hosts() -> Result<Vec<Host>, Error> {
      let events = Self::events()?;
      Ok(Host::ALL
         .into_iter()
         .filter(|host| events.join(format!("{host}.events")).is_file())
         .collect())
   }
}

pub fn home() -> PathBuf {
   env::temp_dir().join(format!("velacord-harness-{}", std::process::id()))
}

pub struct Session {
   name:    String,
   files:   PathBuf,
   receive: Receive,
   taken:   Taken,
}

impl Session {
   pub fn start(paths: &Paths, host: Host, name: &str) -> Result<Self, Error> {
      let read = |path: &Path| {
         fs::read(path).map_err(|source| {
            Error::Io {
               path: path.to_owned(),
               source,
            }
         })
      };
      let names = String::from_utf8_lossy(&read(&paths.events)?).into_owned();
      let (receive, taken, registry) = gateway(&paths.stand_in, &names)?;
      let bytes = read(&paths.plugins.join(format!("{name}.wasm")))?;
      let files = home();
      let home = files.join("velacord");
      let store = files.join("store").join(ACCOUNT.to_string());
      let made = |source| {
         Error::Io {
            path: store.clone(),
            source,
         }
      };
      fs::create_dir_all(&store).map_err(made)?;
      fs::write(store.join("cache.sqlite"), []).map_err(made)?;

      RECORDER.run_as(host).map_err(Error::Calls)?;
      let commands = paths.events.with_extension("commands");
      if commands.is_file() {
         RECORDER.pin_commands(&String::from_utf8_lossy(&read(&commands)?));
      }

      let start = |err: phoenix_runtime::Error| Error::Start(err.to_string());
      let image = phoenix_runtime::target().map_err(start)?;
      phoenix_runtime::hook_walked(&image, registry).map_err(start)?;
      let bundled = vec![Plugin {
         name: name.to_owned(),
         code: bytes,
      }];
      phoenix_runtime::start_hooked(&RECORDER, image, home, bundled).map_err(start)?;
      let session = Self {
         name: name.to_owned(),
         files,
         receive,
         taken,
      };
      session.wait()?;
      session.turn(true)?;
      Ok(session)
   }

   #[must_use]
   pub fn name(&self) -> &str {
      &self.name
   }

   pub fn wait(&self) -> Result<(), Error> {
      settle(SETTLE).then_some(()).ok_or(Error::Busy)
   }

   pub fn turn(&self, on: bool) -> Result<(), Error> {
      phoenix_runtime::set_enabled(&self.name, on);
      self.wait()
   }

   pub fn state(&self) -> Result<PluginState, Error> {
      phoenix_runtime::plugins()
         .into_iter()
         .find(|plugin| plugin.name == self.name)
         .map(|plugin| plugin.state)
         .ok_or(Error::Unlisted)
   }

   pub fn receive(&self, frame: &str) -> Result<bool, Error> {
      let taken = unsafe { (self.receive)(frame.as_ptr(), frame.len()) };
      self.wait()?;
      Ok(taken)
   }

   #[must_use]
   pub fn taken(&self) -> Option<String> {
      let mut payload = vec![0; 1 << 16];
      let len = unsafe { (self.taken)(payload.as_mut_ptr(), payload.len()) };
      payload.truncate(len);
      String::from_utf8(payload)
         .ok()
         .filter(|payload| !payload.is_empty())
   }

   #[must_use]
   pub fn trace(&self) -> Vec<String> {
      RECORDER.trace()
   }

   #[must_use]
   pub fn kept(&self) -> BTreeSet<String> {
      RECORDER.kept()
   }
}

impl Drop for Session {
   fn drop(&mut self) {
      let _ = fs::remove_dir_all(&self.files);
   }
}

fn gateway(stand_in: &Path, names: &str) -> Result<(Receive, Taken, GatewayRegistry), Error> {
   let failed = |message: String| {
      Error::StandIn {
         path: stand_in.to_owned(),
         message,
      }
   };
   let path = stand_in
      .canonicalize()
      .map_err(|err| failed(err.to_string()))?;
   let symbol = library(&path).map_err(failed)?;
   let symbol = |name: &CStr| {
      let found = symbol(name);
      (!found.is_null())
         .then_some(found)
         .ok_or_else(|| failed(format!("no {}", name.to_string_lossy())))
   };
   let (receive, taken, events) = unsafe {
      (
         std::mem::transmute::<*mut c_void, Receive>(symbol(c"stand_in_gateway_receive")?),
         std::mem::transmute::<*mut c_void, Taken>(symbol(c"stand_in_gateway_taken")?),
         std::mem::transmute::<*mut c_void, Events>(symbol(c"stand_in_gateway_events")?),
      )
   };
   let table = unsafe { events(names.as_ptr(), names.len()) };
   let entries = names
      .lines()
      .filter(|name| !name.is_empty())
      .enumerate()
      .map(|(at, name)| {
         let record = unsafe { table.add(at * RECORD) };
         GatewayEntry {
            name:    name.to_owned(),
            slots:   vec![record as usize],
            handler: unsafe { *record.add(RECORD - 1) },
         }
      })
      .collect();
   Ok((receive, taken, GatewayRegistry::from_entries(entries)))
}

#[cfg(unix)]
fn library(path: &Path) -> Result<impl Fn(&CStr) -> *mut c_void, String> {
   use std::ffi::CString;

   let name = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|err| err.to_string())?;
   let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
   if handle.is_null() {
      let message = unsafe { CStr::from_ptr(libc::dlerror()) }.to_string_lossy();
      return Err(message.into_owned());
   }
   Ok(move |name: &CStr| unsafe { libc::dlsym(handle, name.as_ptr()) })
}

#[cfg(windows)]
fn library(path: &Path) -> Result<impl Fn(&CStr) -> *mut c_void, String> {
   use std::os::windows::ffi::OsStrExt;

   unsafe extern "system" {
      fn LoadLibraryW(name: *const u16) -> *mut c_void;
      fn GetProcAddress(module: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
   }

   let wide: Vec<u16> = path
      .as_os_str()
      .encode_wide()
      .chain(std::iter::once(0))
      .collect();
   let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
   if handle.is_null() {
      return Err(std::io::Error::last_os_error().to_string());
   }
   Ok(move |name: &CStr| unsafe { GetProcAddress(handle, name.as_ptr()) })
}
