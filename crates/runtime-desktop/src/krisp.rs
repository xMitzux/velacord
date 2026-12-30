use std::{
   env,
   ffi::{
      CStr,
      OsStr,
      c_void,
   },
   fs,
   os::unix::ffi::OsStrExt,
   path::{
      Path,
      PathBuf,
   },
   ptr,
   slice,
   sync::OnceLock,
};

use phoenix_hook::image::{
   Image,
   exchange_words,
};

use crate::{
   detour::address_of,
   os::image_base,
   switches::Flag,
};

type Object = *const c_void;
type CheckCall = unsafe extern "C" fn(Object, u32, Object) -> i32;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
   fn SecStaticCodeCheckValidity(code: Object, flags: u32, requirement: Object) -> i32;
   fn SecCodeCopyPath(code: Object, flags: u32, path: *mut Object) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
   fn CFURLGetFileSystemRepresentation(url: Object, resolve: u8, path: *mut u8, room: isize) -> u8;
   fn CFRelease(object: Object);
}

unsafe extern "C" {
   fn _dyld_register_func_for_add_image(added: extern "C" fn(Object, isize));
}

const FINE: i32 = 0;
const REQUIREMENT_FAILED: i32 = -67050;
const CALLS: &[u8] = b"/libdiscord_media_core.dylib";

static OWN_APP: OnceLock<PathBuf> = OnceLock::new();
static CALLS_DONE: Flag = Flag::off();

pub fn install(image: &Image<'static>) {
   let Some(app) = app_of(env::current_exe()) else {
      return log::warn!("krisp: off, because Discord wasn't started from an app bundle");
   };
   OWN_APP.get_or_init(|| app);
   let header = image_base(image);
   if header != 0 {
      unsafe { answer_for(ptr::with_exposed_provenance(header), "Discord") };
   }
   unsafe { _dyld_register_func_for_add_image(library_added) };
}

fn app_of(exe: std::io::Result<PathBuf>) -> Option<PathBuf> {
   let exe = exe.and_then(|exe| exe.canonicalize()).ok()?;
   let app = exe.ancestors().nth(3)?;
   let inside = exe.parent()?.strip_prefix(app).ok()?;
   (inside == Path::new("Contents/MacOS")).then(|| app.to_owned())
}

unsafe fn imports<'a>(header: Object) -> Option<&'a [usize]> {
   let (start, bytes) = unsafe { crate::os::import_table(header) }?;
   let start = ptr::with_exposed_provenance(start);
   Some(unsafe { slice::from_raw_parts(start, bytes / size_of::<usize>()) })
}

unsafe fn answer_for(header: Object, name: &str) {
   let Some(imports) = (unsafe { imports(header) }) else {
      return log::warn!("krisp: the signature check of {name} stays, it has no __got");
   };
   let apples = address_of(SecStaticCodeCheckValidity as CheckCall);
   let own = address_of(check as CheckCall);
   let places = imports
      .iter()
      .filter(|&&import| import == apples)
      .map(|import| (ptr::from_ref(import).expose_provenance(), own))
      .collect::<Vec<_>>();
   if places.is_empty() {
      return log::warn!("krisp: off, because {name} never asks for SecStaticCodeCheckValidity");
   }
   match unsafe { exchange_words(&places) } {
      Ok(_) => log::info!("krisp: following the signature check of {name}"),
      Err(err) => log::warn!("krisp: {name} {err}"),
   }
}

unsafe fn is_calls(header: Object) -> bool {
   let mut info = unsafe { std::mem::zeroed::<libc::Dl_info>() };
   let known = unsafe { libc::dladdr(header, &raw mut info) } != 0 && !info.dli_fname.is_null();
   known
      && unsafe { CStr::from_ptr(info.dli_fname) }
         .to_bytes()
         .ends_with(CALLS)
}

extern "C" fn library_added(header: Object, _slide: isize) {
   if unsafe { is_calls(header) } && CALLS_DONE.turn(true) {
      unsafe { answer_for(header, "media core") };
   }
}

unsafe extern "C" fn check(code: Object, flags: u32, requirement: Object) -> i32 {
   let answer = unsafe { SecStaticCodeCheckValidity(code, flags, requirement) };
   let is_ours = || {
      OWN_APP
         .get()
         .is_some_and(|own| unsafe { place_of(code) }.as_ref() == Some(own))
   };
   if answer != REQUIREMENT_FAILED || !is_ours() {
      return answer;
   }
   log::info!("krisp: this bundle meets Discord's signature rules now");
   FINE
}

unsafe fn place_of(code: Object) -> Option<PathBuf> {
   let mut url = ptr::null();
   let mut path = [0_u8; libc::PATH_MAX as usize];
   let room = path.len().cast_signed();
   let known = !code.is_null() && unsafe { SecCodeCopyPath(code, 0, &raw mut url) } == FINE;
   if !known || url.is_null() {
      return None;
   }
   let written = unsafe { CFURLGetFileSystemRepresentation(url, 1, path.as_mut_ptr(), room) };
   unsafe { CFRelease(url) };
   let path = CStr::from_bytes_until_nul(&path).ok()?;
   let path = (written != 0).then(|| OsStr::from_bytes(path.to_bytes()))?;
   fs::canonicalize(path).ok()
}
