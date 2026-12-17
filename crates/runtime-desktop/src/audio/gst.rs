use std::{
   ffi::{
      CStr,
      CString,
      c_char,
      c_int,
      c_uint,
      c_void,
   },
   os::unix::ffi::OsStrExt as _,
   path::Path,
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

const OPEN_MOST: Duration = Duration::from_secs(3);
const STEP_NS: u64 = 100_000_000;
const STATE_NULL: c_int = 1;
const STATE_PLAYING: c_int = 4;
const STATE_FAILED: c_int = 0;
const ENDED: c_uint = 1;
const ERROR: c_uint = 1 << 1;
const READY: c_uint = 1 << 21;

type Object = *mut c_void;

#[repr(C)]
struct Message {
   kind:         usize,
   refs:         c_int,
   lock:         c_int,
   flags:        c_uint,
   copy:         *const c_void,
   dispose:      *const c_void,
   free:         *const c_void,
   priv_uint:    c_uint,
   priv_pointer: *const c_void,
   message:      c_uint,
}

struct Gst {
   init:     unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char, *mut c_void) -> c_int,
   make:     unsafe extern "C" fn(*const c_char, *const c_char) -> Object,
   uri:      unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> *mut c_char,
   set:      unsafe extern "C" fn(Object, *const c_char, *const c_char),
   state:    unsafe extern "C" fn(Object, c_int) -> c_int,
   bus:      unsafe extern "C" fn(Object) -> Object,
   pop:      unsafe extern "C" fn(Object, u64, c_uint) -> *mut Message,
   sink:     unsafe extern "C" fn(Object) -> Object,
   unref:    unsafe extern "C" fn(Object),
   drop_msg: unsafe extern "C" fn(*mut Message),
   free:     unsafe extern "C" fn(*mut c_void),
}

unsafe fn symbol<F: Copy>(lib: *mut c_void, name: &CStr) -> Option<F> {
   const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
   let found = unsafe { libc::dlsym(lib, name.as_ptr()) };
   if found.is_null() {
      log::warn!("sound: libgstreamer has no {}", name.to_string_lossy());
      return None;
   }
   Some(unsafe { std::mem::transmute_copy(&found) })
}

impl Gst {
   fn load() -> Option<Self> {
      let gst = unsafe {
         let lib = libc::dlopen(c"libgstreamer-1.0.so.0".as_ptr(), libc::RTLD_NOW);
         if lib.is_null() {
            log::info!("sound: no libgstreamer, command line players take over");
            return None;
         }
         Self {
            init:     symbol(lib, c"gst_init_check")?,
            make:     symbol(lib, c"gst_element_factory_make")?,
            uri:      symbol(lib, c"gst_filename_to_uri")?,
            set:      symbol(lib, c"gst_util_set_object_arg")?,
            state:    symbol(lib, c"gst_element_set_state")?,
            bus:      symbol(lib, c"gst_element_get_bus")?,
            pop:      symbol(lib, c"gst_bus_timed_pop_filtered")?,
            sink:     symbol(lib, c"gst_object_ref_sink")?,
            unref:    symbol(lib, c"gst_object_unref")?,
            drop_msg: symbol(lib, c"gst_mini_object_unref")?,
            free:     symbol(lib, c"g_free")?,
         }
      };
      if unsafe { (gst.init)(ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) } == 0 {
         log::warn!("sound: GStreamer did not start");
         return None;
      }
      Some(gst)
   }

   fn get() -> Option<&'static Self> {
      static GST: OnceLock<Option<Gst>> = OnceLock::new();
      GST.get_or_init(Self::load).as_ref()
   }
}

pub struct Stream {
   gst:    &'static Gst,
   player: Object,
   bus:    Object,
   ended:  bool,
}

impl Stream {
   pub fn start(
      path: &Path,
      volume: u8,
      stop: &AtomicBool,
   ) -> Option<Result<Self, &'static str>> {
      let gst = Gst::get()?;
      Some(Self::open(gst, path, volume, stop))
   }

   fn open(
      gst: &'static Gst,
      path: &Path,
      volume: u8,
      stop: &AtomicBool,
   ) -> Result<Self, &'static str> {
      let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| "not a file name")?;
      let volume = CString::new(format!("{:.2}", f32::from(volume.min(100)) / 100.0))
         .map_err(|_| "not a volume")?;
      let mut stream = unsafe {
         let player = (gst.make)(c"playbin".as_ptr(), ptr::null());
         if player.is_null() {
            return Err("playbin is not installed");
         }
         (gst.sink)(player);
         let bus = (gst.bus)(player);
         Self { gst, player, bus, ended: false }
      };
      if stream.bus.is_null() {
         return Err("playbin has no bus");
      }
      unsafe {
         let uri = (gst.uri)(path.as_ptr(), ptr::null_mut());
         if uri.is_null() {
            return Err("the file has no address");
         }
         (gst.set)(stream.player, c"uri".as_ptr(), uri);
         (gst.free)(uri.cast());
         (gst.set)(stream.player, c"flags".as_ptr(), c"audio+soft-volume".as_ptr());
         (gst.set)(stream.player, c"volume".as_ptr(), volume.as_ptr());
         if (gst.state)(stream.player, STATE_PLAYING) == STATE_FAILED {
            return Err("it did not start");
         }
      }
      let started = Instant::now();
      while started.elapsed() < OPEN_MOST && !stop.load(Ordering::Acquire) {
         match stream.next(READY | ENDED | ERROR) {
            Some(ERROR) => return Err("it can't be decoded or there is no sound output"),
            Some(kind) => {
               stream.ended = kind == ENDED;
               return Ok(stream);
            },
            None => {},
         }
      }
      Err("it did not start in time")
   }

   fn next(&self, kinds: c_uint) -> Option<c_uint> {
      unsafe {
         let message = (self.gst.pop)(self.bus, STEP_NS, kinds);
         if message.is_null() {
            return None;
         }
         let kind = (*message).message;
         (self.gst.drop_msg)(message);
         Some(kind)
      }
   }

   pub fn playing(&mut self) -> bool {
      self.ended |= self.next(ENDED | ERROR).is_some();
      !self.ended
   }
}

impl Drop for Stream {
   fn drop(&mut self) {
      unsafe {
         (self.gst.state)(self.player, STATE_NULL);
         if !self.bus.is_null() {
            (self.gst.unref)(self.bus);
         }
         (self.gst.unref)(self.player);
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   #[cfg(target_pointer_width = "64")]
   fn the_message_kind_follows_the_mini_object() {
      assert_eq!(std::mem::offset_of!(Message, message), 64);
   }
}
