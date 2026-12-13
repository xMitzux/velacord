use std::{
   ffi::{
      CStr,
      OsStr,
      c_char,
      c_void,
   },
   os::unix::ffi::OsStrExt,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_hook::image::{
   Image,
   swap_words,
};

use crate::os::{
   DesktopOs,
   Os,
};

type CfRef = *const c_void;

const REQ_FAILED: i32 = -67050;

static BUNDLE: OnceLock<PathBuf> = OnceLock::new();

static MEDIA_CORE: AtomicBool = AtomicBool::new(false);

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
   fn SecStaticCodeCheckValidity(code: CfRef, flags: u32, requirement: CfRef) -> i32;
   fn SecCodeCopyPath(code: CfRef, flags: u32, path: *mut CfRef) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
   fn CFURLGetFileSystemRepresentation(url: CfRef, resolve: u8, buf: *mut u8, len: isize) -> u8;
   fn CFRelease(object: CfRef);
}

unsafe extern "C" {
   fn _dyld_register_func_for_add_image(added: extern "C" fn(*const c_void, isize));
   fn getsectiondata(
      header: *const c_void,
      segment: *const c_char,
      section: *const c_char,
      size: *mut libc::c_ulong,
   ) -> *mut u8;
}

pub fn install(image: &Image<'static>) {
   let Some(bundle) = own_bundle() else {
      log::warn!("krisp: Discord isn't running from an app bundle, Krisp stays off");
      return;
   };
   let _ = BUNDLE.set(bundle);
   let header = Os::image_base(image);
   if header != 0 {
      hook_got(
         header as *const c_void,
         |slot| image.read_usize(slot),
         "Discord",
      );
   }
   unsafe { _dyld_register_func_for_add_image(media_core_added) };
}

fn hook_got(header: *const c_void, read: impl Fn(usize) -> Option<usize>, label: &str) {
   let mut len: libc::c_ulong = 0;
   let start = unsafe {
      getsectiondata(
         header,
         c"__DATA_CONST".as_ptr(),
         c"__got".as_ptr(),
         &raw mut len,
      )
   };
   if start.is_null() {
      log::warn!("krisp: {label} has no __got, its signature check stays");
      return;
   }
   let start = start.addr();
   let len = usize::try_from(len).unwrap_or(0);
   let target = SecStaticCodeCheckValidity as *const () as usize;
   let slots = (start..start + len)
      .step_by(size_of::<usize>())
      .filter(|&slot| read(slot) == Some(target))
      .map(|slot| (slot, check_validity as *const () as usize))
      .collect::<Vec<_>>();
   if slots.is_empty() {
      log::warn!("krisp: {label} doesn't import SecStaticCodeCheckValidity, Krisp stays off");
      return;
   }
   match unsafe { swap_words(&slots) } {
      Ok(_) => log::info!("krisp: hooked {label}'s code signature check"),
      Err(err) => log::warn!("krisp: {label} {err}"),
   }
}

extern "C" fn media_core_added(header: *const c_void, _slide: isize) {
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
   if !path.to_bytes().ends_with(b"/libdiscord_media_core.dylib")
      || MEDIA_CORE.swap(true, Ordering::AcqRel)
   {
      return;
   }
   hook_got(
      header,
      |slot| {
         Some(unsafe { (slot as *const usize).read_unaligned() })
      },
      "media core",
   );
}

fn own_bundle() -> Option<PathBuf> {
   let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
   let macos = exe.parent()?;
   let contents = macos.parent()?;
   (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents")
      .then(|| contents.parent().map(Path::to_path_buf))
      .flatten()
}

unsafe extern "C" fn check_validity(code: CfRef, flags: u32, requirement: CfRef) -> i32 {
   let status = unsafe { SecStaticCodeCheckValidity(code, flags, requirement) };
   if status == REQ_FAILED
      && BUNDLE
         .get()
         .is_some_and(|own| unsafe { path_of(code) }.as_ref() == Some(own))
   {
      log::info!("krisp: passing Discord's signature requirement for this bundle");
      return 0;
   }
   status
}

unsafe fn path_of(code: CfRef) -> Option<PathBuf> {
   let mut url: CfRef = std::ptr::null();
   if code.is_null() || unsafe { SecCodeCopyPath(code, 0, &raw mut url) } != 0 || url.is_null() {
      return None;
   }
   let mut buf = [0u8; libc::PATH_MAX as usize];
   let ok = unsafe {
      CFURLGetFileSystemRepresentation(url, 1, buf.as_mut_ptr(), buf.len().cast_signed())
   } != 0;
   unsafe { CFRelease(url) };
   let path = CStr::from_bytes_until_nul(&buf).ok().filter(|_| ok)?;
   Path::new(OsStr::from_bytes(path.to_bytes()))
      .canonicalize()
      .ok()
}
