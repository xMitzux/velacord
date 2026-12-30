use std::{
   ffi::{
      CStr,
      c_void,
   },
   path::Path,
};

use misstep::{
   Result,
   ResultExt as _,
   ensure,
};
use phoenix_sigs::registry::{
   EventRow,
   EventTable,
};

const EVENT_WORDS: usize = 3;
const HANDLER_WORD: usize = 2;
const LONGEST_EVENT: usize = 1 << 16;

type Events = unsafe extern "C" fn(*const u8, usize) -> *const usize;
type Receive = unsafe extern "C" fn(*const u8, usize) -> bool;
type Taken = unsafe extern "C" fn(*mut u8, usize) -> usize;

pub struct StandIn {
   receive: Receive,
   taken:   Taken,
}

impl StandIn {
   pub fn load(file: &Path, events: &str) -> Result<(Self, EventTable)> {
      let library = Library::open(&file.canonicalize()?)?;
      let (this, table) = unsafe {
         let receive = library.symbol(c"stand_in_gateway_receive")?;
         let taken = library.symbol(c"stand_in_gateway_taken")?;
         let table = library.symbol(c"stand_in_gateway_events")?;
         let this = Self {
            receive: std::mem::transmute::<*mut c_void, Receive>(receive),
            taken:   std::mem::transmute::<*mut c_void, Taken>(taken),
         };
         let table = std::mem::transmute::<*mut c_void, Events>(table);
         (this, table(events.as_ptr(), events.len()))
      };
      ensure!(!table.is_null(), "it gave no table of events");

      let names = events.lines().filter(|name| !name.is_empty());
      let entries = names.enumerate().map(|(at, name)| {
         let event = unsafe { table.add(at * EVENT_WORDS) };
         EventRow {
            name:    name.to_owned(),
            slots:   vec![event as usize],
            handler: unsafe { event.add(HANDLER_WORD).read() },
         }
      });
      Ok((this, EventTable::from_entries(entries.collect())))
   }

   pub fn receive(&self, frame: &str) -> bool {
      unsafe { (self.receive)(frame.as_ptr(), frame.len()) }
   }

   pub fn take(&self) -> Option<String> {
      let mut event = vec![0; LONGEST_EVENT];
      let len = unsafe { (self.taken)(event.as_mut_ptr(), event.len()) };
      event.truncate(len);
      let event = String::from_utf8(event).ok()?;
      (!event.is_empty()).then_some(event)
   }
}

struct Library(*mut c_void);

impl Library {
   fn symbol(&self, name: &CStr) -> Result<*mut c_void> {
      let found = unsafe { system::symbol(self.0, name) };
      ensure!(!found.is_null(), "it has no {}", name.to_string_lossy());
      Ok(found)
   }

   fn open(file: &Path) -> Result<Self> {
      let library =
         system::open(file).with_context(|| format!("{} does not load", file.display()))?;
      Ok(Self(library))
   }
}

#[cfg(unix)]
mod system {
   use std::{
      ffi::{
         CStr,
         CString,
         c_void,
      },
      path::Path,
   };

   use misstep::{
      Result,
      ensure,
   };

   pub fn open(file: &Path) -> Result<*mut c_void> {
      let name = CString::new(file.as_os_str().as_encoded_bytes())?;
      let library = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
      ensure!(!library.is_null(), "{}", refusal());
      Ok(library)
   }

   fn refusal() -> String {
      let reason = unsafe {
         libc::dlerror()
            .as_ref()
            .map(|reason| CStr::from_ptr(reason))
      };
      let reason = reason.unwrap_or(c"nobody said why");
      reason.to_string_lossy().into_owned()
   }

   pub unsafe fn symbol(library: *mut c_void, name: &CStr) -> *mut c_void {
      unsafe { libc::dlsym(library, name.as_ptr()) }
   }
}

#[cfg(windows)]
mod system {
   use std::{
      ffi::{
         CStr,
         c_char,
         c_void,
      },
      io,
      iter,
      os::windows::ffi::OsStrExt as _,
      path::Path,
   };

   use misstep::Result;

   unsafe extern "system" {
      fn LoadLibraryW(name: *const u16) -> *mut c_void;
      fn GetProcAddress(library: *mut c_void, name: *const c_char) -> *mut c_void;
   }

   pub fn open(file: &Path) -> Result<*mut c_void> {
      let name = file.as_os_str().encode_wide().chain(iter::once(0));
      let name = name.collect::<Vec<u16>>();
      let library = unsafe { LoadLibraryW(name.as_ptr()) };
      if library.is_null() {
         return Err(io::Error::last_os_error().into());
      }
      Ok(library)
   }

   pub unsafe fn symbol(library: *mut c_void, name: &CStr) -> *mut c_void {
      unsafe { GetProcAddress(library, name.as_ptr()) }
   }
}
