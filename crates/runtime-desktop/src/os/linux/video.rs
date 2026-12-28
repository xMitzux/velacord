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
      atomic::{
         AtomicPtr,
         Ordering,
      },
   },
};

use phoenix_hook::{
   Inline,
   image::Image,
};
use phoenix_sigs::locate::video;

use crate::{
   detour::{
      Original,
      function_at,
   },
   host::text_at,
   located::{
      self,
      LazyIndex,
   },
};

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   skip_the_scaler(image, ix);
   allow_the_plain_decoder(image, ix);
   offer_system_frames();
   #[cfg(target_arch = "x86_64")]
   play_while_loading(image, ix);
}

fn skip_the_scaler(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let skip = located::get("locate::video::va_scaler", || video::va_scaler(ix));
   let skip = match skip {
      Ok(skip) => skip,
      Err(err) => {
         log::warn!("desktop video: {err}, clips keep vapostproc");
         return;
      },
   };
   match unsafe { image.write_code(skip.site, &skip.patched[..skip.len]) } {
      Ok(()) => log::info!("desktop video: skipping vapostproc @ {:#x}", skip.site),
      Err(err) => log::warn!("desktop video: {err}"),
   }
}

#[cfg(target_arch = "x86_64")]
fn play_while_loading(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let place = located::get("locate::http_source_check", || {
      video::http_source_check(ix)
   });
   let place = match place {
      Ok(place) => place,
      Err(err) => {
         log::warn!("desktop video: {err}, HTTP video keeps downloading before playback");
         return;
      },
   };
   if place.shipped == place.patched {
      log::info!("desktop video: Discord already looks for an HTTP source");
      return;
   }
   if !has_tls() {
      log::warn!(
         "desktop video: no GIO TLS backend, HTTPS video keeps downloading before playback"
      );
      return;
   }
   match unsafe { image.write_code(place.site, &place.patched[..place.len]) } {
      Ok(()) => log::info!("desktop video: enabled HTTP source detection"),
      Err(err) => log::warn!("desktop video: {err}"),
   }
}

struct Library(NonNull<c_void>);

impl Library {
   fn open(name: &CStr) -> Option<Self> {
      NonNull::new(unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) }).map(Self)
   }

   fn address(&self, name: &CStr) -> Option<NonNull<c_void>> {
      NonNull::new(unsafe { libc::dlsym(self.0.as_ptr(), name.as_ptr()) })
   }

   #[cfg(target_arch = "x86_64")]
   fn function<F: Copy>(&self, name: &CStr) -> Option<F> {
      let address = self.address(name)?;
      Some(function_at(address.expose_provenance().get()))
   }
}

#[cfg(target_arch = "x86_64")]
fn has_tls() -> bool {
   type Backend = unsafe extern "C" fn() -> *mut c_void;
   type SupportsTls = unsafe extern "C" fn(*mut c_void) -> libc::c_int;

   let asked = || {
      let gio = Library::open(c"libgio-2.0.so.0")?;
      let backend = gio.function::<Backend>(c"g_tls_backend_get_default")?;
      let supports = gio.function::<SupportsTls>(c"g_tls_backend_supports_tls")?;
      let backend = NonNull::new(unsafe { backend() })?;
      Some(unsafe { supports(backend.as_ptr()) } != 0)
   };
   asked().unwrap_or(false)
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

fn allow_the_plain_decoder(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = located::get("locate::video_fallbacks", || video::video_fallbacks(ix));
   let found = match found {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop video: {err}, avdec_h264 stays refused");
         return;
      },
   };
   REFUSED.get_or_init(|| found.table);
   if unsafe { IS_LISTED.at_entry(image, found.contains, on_is_listed, "desktop video") } {
      log::info!("desktop video: avdec_h264 allowed @ {:#x}", found.contains);
   }
}

unsafe extern "C" fn on_is_listed(names: *const [Name; 2], table: usize, len: usize) -> bool {
   if REFUSED.get() == Some(&table) {
      let names = unsafe { names.read() }.map(|name| unsafe { text_at(name.ptr, name.len) });
      if names == [Some("libav"), Some("avdec_h264")] {
         return true;
      }
   }
   unsafe { (IS_LISTED.function())(names, table, len) }
}

type CapsOf = unsafe extern "C" fn(*const c_char) -> *mut c_void;

static CAPS_OF: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

fn offer_system_frames() {
   let Some(gstreamer) = Library::open(c"libgstreamer-1.0.so.0") else {
      log::info!("desktop video: no libgstreamer, zero-copy caps stay");
      return;
   };
   let detour = NonNull::new((on_caps_of as *const ()).cast_mut().cast());
   let places = gstreamer.address(c"gst_caps_from_string").zip(detour);
   let Some((target, detour)) = places else {
      log::warn!("desktop video: libgstreamer has no gst_caps_from_string");
      return;
   };
   match unsafe { Inline::attach_into(target, detour, &CAPS_OF) } {
      Ok(_) => log::info!("desktop video: zero-copy sink also takes system memory"),
      Err(err) => log::warn!("desktop video: {err}"),
   }
}

fn with_system_memory(caps: &CStr) -> Option<Vec<u8>> {
   const ZERO_COPY: &[u8] = b"video/x-raw(memory:DMABuf),format=DMA_DRM,";
   const SYSTEM: &[u8] = b";video/x-raw,format=(string){NV12,I420}\0";

   let caps = caps.to_bytes();
   caps
      .starts_with(ZERO_COPY)
      .then(|| [caps, SYSTEM].concat())
}

unsafe extern "C" fn on_caps_of(text: *const c_char) -> *mut c_void {
   let caps_of: CapsOf = function_at(CAPS_OF.load(Ordering::Acquire).expose_provenance());
   let caps = NonNull::new(text.cast_mut());
   let longer =
      caps.and_then(|caps| with_system_memory(unsafe { CStr::from_ptr(caps.as_ptr()) }));
   let text = longer
      .as_ref()
      .map_or(text, |longer| longer.as_ptr().cast());
   unsafe { caps_of(text) }
}
