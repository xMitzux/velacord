use std::{
   env,
   ffi::{
      CStr,
      OsStr,
      c_char,
      c_ulong,
      c_void,
   },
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
   swap_words,
};

use crate::{
   detour::address_of,
   os::image_base,
   switches::Flag,
};

type Object = *const c_void;
type CheckFn = unsafe extern "C" fn(Object, u32, Object) -> i32;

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
   fn getsectiondata(
      header: Object,
      segment: *const c_char,
      section: *const c_char,
      size: *mut c_ulong,
   ) -> *mut u8;
}

const FINE: i32 = 0;
const REQUIREMENT_FAILED: i32 = -67050;
const CALLS: &[u8] = b"/libdiscord_media_core.dylib";

static OWN_APP: OnceLock<PathBuf> = OnceLock::new();
static CALLS_DONE: Flag = Flag::off();

pub fn install(image: &Image<'static>) {
   let Some(app) = app_of(env::current_exe()) else {
      return log::warn!("krisp: Discord isn't running from an app bundle, Krisp stays off");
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
   let mut size = 0;
   let start = unsafe {
      getsectiondata(
         header,
         c"__DATA_CONST".as_ptr(),
         c"__got".as_ptr(),
         &raw mut size,
      )
   };
   if start.is_null() {
      return None;
   }
   let count = usize::try_from(size).ok()? / size_of::<usize>();
   Some(unsafe { slice::from_raw_parts(start.cast(), count) })
}

unsafe fn answer_for(header: Object, name: &str) {
   let Some(imports) = (unsafe { imports(header) }) else {
      return log::warn!("krisp: {name} has no __got, its signature check stays");
   };
   let apples = address_of(SecStaticCodeCheckValidity as CheckFn);
   let own = address_of(check as CheckFn);
   let places = imports
      .iter()
      .filter(|&&import| import == apples)
      .map(|import| (ptr::from_ref(import).expose_provenance(), own))
      .collect::<Vec<_>>();
   if places.is_empty() {
      return log::warn!(
         "krisp: {name} doesn't import SecStaticCodeCheckValidity, Krisp stays off"
      );
   }
   match unsafe { swap_words(&places) } {
      Ok(_) => log::info!("krisp: hooked {name}'s code signature check"),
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
   log::info!("krisp: passing Discord's signature requirement for this bundle");
   FINE
}

unsafe fn place_of(code: Object) -> Option<PathBuf> {
   let mut url = ptr::null();
   if code.is_null() || unsafe { SecCodeCopyPath(code, 0, &raw mut url) } != FINE || url.is_null() {
      return None;
   }
   let mut path = [0_u8; libc::PATH_MAX as usize];
   let written = unsafe {
      let written =
         CFURLGetFileSystemRepresentation(url, 1, path.as_mut_ptr(), path.len().cast_signed());
      CFRelease(url);
      written != 0
   };
   let path = CStr::from_bytes_until_nul(&path).ok().filter(|_| written)?;
   Path::new(OsStr::from_bytes(path.to_bytes()))
      .canonicalize()
      .ok()
}
