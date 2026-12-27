use std::{
   ffi::{
      CStr,
      c_void,
   },
   path::Path,
   ptr,
};

#[cfg(windows)]
unsafe fn open_file(path: &Path) -> Result<*mut c_void, String> {
   use std::os::windows::ffi::OsStrExt as _;

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn LoadLibraryW(file: *const u16) -> *mut c_void;
   }

   let file = Vec::from_iter(path.as_os_str().encode_wide().chain([0]));
   let module = unsafe { LoadLibraryW(file.as_ptr()) };
   if module.is_null() {
      return Err(std::io::Error::last_os_error().to_string());
   }
   Ok(module)
}

#[cfg(windows)]
unsafe fn find(module: *mut c_void, name: &CStr) -> *mut c_void {
   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetProcAddress(module: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
   }

   unsafe { GetProcAddress(module, name.as_ptr()) }
}

#[cfg(unix)]
unsafe fn open_file(path: &Path) -> Result<*mut c_void, String> {
   use std::{
      ffi::CString,
      os::unix::ffi::OsStrExt as _,
   };

   let file = CString::new(path.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
   let module = unsafe { libc::dlopen(file.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
   if !module.is_null() {
      return Ok(module);
   }
   let problem = unsafe { libc::dlerror() };
   if problem.is_null() {
      return Err("dlopen failed".to_owned());
   }
   Err(
      unsafe { CStr::from_ptr(problem) }
         .to_string_lossy()
         .into_owned(),
   )
}

#[cfg(unix)]
unsafe fn find(module: *mut c_void, name: &CStr) -> *mut c_void {
   unsafe { libc::dlsym(module, name.as_ptr()) }
}

#[derive(Clone, Copy)]
pub(super) struct Module(usize);

impl Module {
   #[cfg(test)]
   pub(super) const NONE: Self = Self(0);

   pub(super) unsafe fn open(path: &Path) -> Result<Self, String> {
      let module = unsafe { open_file(path) };
      let module = module.map_err(|problem| format!("{}: {problem}", path.display()))?;
      Ok(Self(module.expose_provenance()))
   }

   pub(super) unsafe fn symbol<F: Copy>(self, name: &CStr) -> Option<F> {
      const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
      let found = unsafe { find(ptr::with_exposed_provenance_mut(self.0), name) };
      (!found.is_null()).then(|| unsafe { std::mem::transmute_copy(&found) })
   }
}

pub(super) fn file_name(sha256: &str) -> String {
   format!("{sha256}.{}", std::env::consts::DLL_EXTENSION)
}
