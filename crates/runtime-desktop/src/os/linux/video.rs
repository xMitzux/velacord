use std::{
   ffi::{
      CStr,
      c_char,
      c_void,
   },
   ptr::{
      self,
      NonNull,
   },
   sync::{
      OnceLock,
      atomic::AtomicPtr,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::video;

use crate::{
   detour::{
      Original,
      function_in,
   },
   host::words_at,
   library::Library,
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
};

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   skip_the_scaler(image, ix);
   allow_the_plain_decoder(image, ix);
   propose_own_frames();
   #[cfg(target_arch = "x86_64")]
   play_while_loading(image, ix);
}

fn skip_the_scaler(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("locate::video::scaler_for_va", || video::scaler_for_va(ix));
   if let Some(skip) = found.or_warn("desktop video", "clips still go through vapostproc")
      && rewrite(image, skip.site, &skip.patched[..skip.len])
   {
      log::info!("video: leaving out vapostproc at {:#x}", skip.site);
   }
}

fn rewrite(image: &Image<'static>, site: usize, code: &[u8]) -> bool {
   let written = unsafe { image.write_code(site, code) };
   written.or_warn("desktop video", "").is_some()
}

#[cfg(target_arch = "x86_64")]
fn play_while_loading(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("locate::checks_http_source", || {
      video::checks_http_source(ix)
   });
   let otherwise = "videos are downloaded before they play";
   let Some(check) = found.or_warn("desktop video", otherwise) else {
      return;
   };
   if check.shipped == check.patched {
      log::info!("desktop video: Discord already looks for an HTTP source");
   } else if !has_tls() {
      log::warn!("video: GIO has no TLS, so HTTPS videos are downloaded before they play");
   } else if rewrite(image, check.site, &check.patched[..check.len]) {
      log::info!("video: sources on HTTP are recognized");
   }
}

#[cfg(target_arch = "x86_64")]
fn has_tls() -> bool {
   type Backend = unsafe extern "C" fn() -> *mut c_void;
   type SupportsTls = unsafe extern "C" fn(*mut c_void) -> libc::c_int;

   let supports_tls = || unsafe {
      let gio = Library::open(c"libgio-2.0.so.0")?;
      let backend: Backend = gio.get(c"g_tls_backend_get_default").ok()?;
      let supports: SupportsTls = gio.get(c"g_tls_backend_supports_tls").ok()?;
      let backend = backend();
      Some(!backend.is_null() && supports(backend) != 0)
   };
   supports_tls().unwrap_or(false)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Name {
   ptr: *const u8,
   len: usize,
}

type IsListed = unsafe extern "C" fn(*const [Name; 2], usize, usize) -> bool;

static IS_LISTED: Original<IsListed> = Original::new();
static REFUSED: OnceLock<usize> = OnceLock::new();

fn allow_the_plain_decoder(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("locate::other_ways_to_play", || {
      video::other_ways_to_play(ix)
   });
   let Some(found) = found.or_warn("desktop video", "avdec_h264 stays refused") else {
      return;
   };
   REFUSED.get_or_init(|| found.table);
   if unsafe { IS_LISTED.at_entry(image, found.contains, on_is_listed, "desktop video") } {
      log::info!("video: avdec_h264 may be used at {:#x}", found.contains);
   }
}

unsafe extern "C" fn on_is_listed(names: *const [Name; 2], table: usize, len: usize) -> bool {
   if REFUSED.get() == Some(&table) {
      let names = unsafe { names.read() }.map(|name| unsafe { words_at(name.ptr, name.len) });
      if names == [Some("libav"), Some("avdec_h264")] {
         return true;
      }
   }
   unsafe { (IS_LISTED.function())(names, table, len) }
}

type CapsOf = unsafe extern "C" fn(*const c_char) -> *mut c_void;

static CAPS_OF: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

fn propose_own_frames() {
   let Some(gstreamer) = Library::open(c"libgstreamer-1.0.so.0") else {
      log::info!("video: libgstreamer is missing, the zero-copy caps stay");
      return;
   };
   let caps_of = on_caps_of as *const ();
   match unsafe { gstreamer.hook(c"gst_caps_from_string", caps_of, &CAPS_OF) } {
      Ok(()) => log::info!("video: the zero-copy sink works with normal memory too"),
      Err(None) => log::warn!("video: gst_caps_from_string isn't in libgstreamer"),
      Err(Some(err)) => log::warn!("trouble with videos: {err}"),
   }
}

fn with_system_memory(caps: &CStr) -> Option<Vec<u8>> {
   const WITHOUT_COPY: &[u8] = b"video/x-raw(memory:DMABuf),format=DMA_DRM,";
   const SYSTEM: &[u8] = b";video/x-raw,format=(string){NV12,I420}\0";

   let caps = caps.to_bytes();
   caps
      .starts_with(WITHOUT_COPY)
      .then(|| [caps, SYSTEM].concat())
}

unsafe extern "C" fn on_caps_of(text: *const c_char) -> *mut c_void {
   let caps_of: CapsOf = function_in(&CAPS_OF);
   let caps = NonNull::new(text.cast_mut());
   let longer = caps.and_then(|caps| with_system_memory(unsafe { CStr::from_ptr(caps.as_ptr()) }));
   let text = longer
      .as_ref()
      .map_or(text, |longer| longer.as_ptr().cast());
   unsafe { caps_of(text) }
}
