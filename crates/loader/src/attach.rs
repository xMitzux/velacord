#[cfg(windows)]
mod windows {
   use std::{
      ffi::c_void,
      io,
   };

   const ATTACHED: u32 = 1;
   const LOADED: i32 = 1;

   type Later = unsafe extern "system" fn(usize);

   #[link(name = "kernel32")]
   unsafe extern "system" {
      safe fn GetCurrentThread() -> *mut c_void;
      fn DisableThreadLibraryCalls(library: *mut c_void) -> i32;
      fn QueueUserAPC(later: Later, thread: *mut c_void, value: usize) -> u32;
   }

   unsafe extern "system" fn unlocked(_: usize) {
      crate::begin();
   }

   #[unsafe(no_mangle)]
   unsafe extern "system" fn DllMain(library: *mut c_void, event: u32, _: *mut c_void) -> i32 {
      if event != ATTACHED {
         return LOADED;
      }
      let queued = unsafe {
         DisableThreadLibraryCalls(library);
         QueueUserAPC(unlocked, GetCurrentThread(), 0)
      };
      if queued == 0 {
         let err = io::Error::last_os_error();
         crate::journal::open();
         log::error!("phoenix could not queue its start: {err}");
      }
      LOADED
   }
}

#[cfg(unix)] pub use unix::library;

#[cfg(unix)]
mod unix {
   use std::{
      env,
      ffi::{
         CStr,
         OsStr,
      },
      mem::MaybeUninit,
      os::unix::ffi::OsStrExt as _,
      path::{
         Path,
         PathBuf,
      },
   };

   use phoenix_sigs::CLIENTS;

   #[cfg(target_os = "macos")]
   const LOADED_BY: (&str, &[u8]) = ("DYLD_INSERT_LIBRARIES", b":");
   #[cfg(not(target_os = "macos"))]
   const LOADED_BY: (&str, &[u8]) = ("LD_PRELOAD", b": ");

   #[used]
   #[cfg_attr(target_os = "macos", unsafe(link_section = "__DATA,__mod_init_func"))]
   #[cfg_attr(not(target_os = "macos"), unsafe(link_section = ".init_array"))]
   static ON_LOAD: extern "C" fn() = loaded;

   extern "C" fn loaded() {
      if !env::current_exe().is_ok_and(|program| is_discord(&program)) {
         return;
      }
      if let Some(library) = library() {
         leave_children_alone(&library);
      }
      crate::begin();
   }

   fn is_discord(program: &Path) -> bool {
      let known = program
         .file_name()
         .is_some_and(|name| CLIENTS.iter().any(|client| name == *client));
      known && settled_in(program)
   }

   #[cfg(target_os = "macos")]
   fn settled_in(program: &Path) -> bool {
      use phoenix_sigs::{
         MACOS_MALLOC,
         MACOS_REEXEC,
      };

      let in_bundle = program
         .parent()
         .is_some_and(|dir| dir.ends_with("Contents/MacOS"));
      in_bundle
         && [MACOS_REEXEC, MACOS_MALLOC]
            .iter()
            .any(|mark| env::var_os(mark).is_some())
   }

   #[cfg(not(target_os = "macos"))]
   const fn settled_in(_: &Path) -> bool {
      true
   }

   pub fn library() -> Option<PathBuf> {
      let mut found = MaybeUninit::<libc::Dl_info>::zeroed();
      let answer = unsafe { libc::dladdr(loaded as *const libc::c_void, found.as_mut_ptr()) };
      let name = unsafe { found.assume_init() }.dli_fname;
      if answer == 0 || name.is_null() {
         return None;
      }
      let name = unsafe { CStr::from_ptr(name) };
      Some(OsStr::from_bytes(name.to_bytes()).into())
   }

   fn leave_children_alone(library: &Path) {
      let (variable, between) = LOADED_BY;
      let (Some(listed), Some(ours)) = (env::var_os(variable), library.file_name()) else {
         return;
      };
      let others = super::without(listed.as_bytes(), between, ours.as_bytes());
      unsafe {
         match others.as_slice() {
            [] => env::remove_var(variable),
            others => env::set_var(variable, OsStr::from_bytes(others)),
         }
      }
   }
}

#[cfg(any(unix, test))]
fn without(listed: &[u8], between: &[u8], ours: &[u8]) -> Vec<u8> {
   let mut others = Vec::with_capacity(listed.len());
   for library in listed.split(|byte| between.contains(byte)) {
      let name = library.rsplit(|byte| *byte == b'/').next();
      if library.is_empty() || name == Some(ours) {
         continue;
      }
      if !others.is_empty() {
         others.push(b':');
      }
      others.extend_from_slice(library);
   }
   others
}

#[cfg(test)]
mod tests {
   use super::without;

   #[test]
   fn only_our_own_library_leaves_the_list() {
      let left = |listed: &str, between: &str| {
         let left = without(listed.as_bytes(), between.as_bytes(), b"libphoenix.so");
         String::from_utf8(left).unwrap()
      };
      assert_eq!(left("/opt/a/libphoenix.so", ": "), "");
      assert_eq!(
         left("/lib/x.so:/opt/libphoenix.so:/lib/y.so", ": "),
         "/lib/x.so:/lib/y.so"
      );
      assert_eq!(
         left("/lib/x.so /opt/libphoenix.so  y.so", ": "),
         "/lib/x.so:y.so"
      );
      assert_eq!(
         left("/a folder/x.dylib:libphoenix.so", ":"),
         "/a folder/x.dylib"
      );
      assert_eq!(
         left("/opt/libphoenix.so.old:/libphoenix.so/x.so", ":"),
         "/opt/libphoenix.so.old:/libphoenix.so/x.so"
      );
      assert_eq!(left("", ":"), "");
   }
}
