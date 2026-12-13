use std::{
   ffi::{
      CStr,
      c_char,
      c_int,
      c_void,
   },
   hint,
   mem,
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   sync::{
      Mutex,
      Once,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicPtr,
         Ordering,
      },
      mpsc,
   },
   thread,
};

use jni_sys::{
   JNI_OK,
   JNI_VERSION_1_6,
   JNIEnv,
   JNINativeInterface__1_6,
   JavaVM,
   jbyte,
   jbyteArray,
   jclass,
   jint,
   jmethodID,
   jsize,
   jstring,
};

pub struct Table(pub JNINativeInterface__1_6);

unsafe impl Send for Table {}
unsafe impl Sync for Table {}

pub static SAVED: OnceLock<Table> = OnceLock::new();

macro_rules! jni {
   ($env:expr, $name:ident $(, $arg:expr)* $(,)?) => {
      ($crate::jvm::table($env).$name)($env $(, $arg)*)
   };
}

#[derive(Clone, Copy)]
pub struct Class {
   slashed: &'static CStr,
   dotted:  &'static CStr,
}

impl Class {
   #[doc(hidden)]
   pub const fn new(slashed: &'static str, dotted: &'static str) -> Self {
      Self {
         slashed: nul_terminated(slashed),
         dotted:  nul_terminated(dotted),
      }
   }

   pub const fn dotted(self) -> &'static CStr {
      self.dotted
   }

   #[doc(hidden)]
   pub const fn slashed(self) -> &'static [u8] {
      self.slashed.to_bytes()
   }

   pub unsafe fn find(self, env: *mut JNIEnv) -> Result<jclass, Missing> {
      let class = unsafe { jni!(env, FindClass, self.slashed.as_ptr()) };
      if class.is_null() {
         unsafe { clear_exception(env) };
         return Err(Missing(self.dotted.to_string_lossy().into_owned()));
      }
      Ok(class)
   }
}

#[doc(hidden)]
pub const fn nul_terminated(text: &'static str) -> &'static CStr {
   match CStr::from_bytes_with_nul(text.as_bytes()) {
      Ok(text) => text,
      Err(_) => panic!("a JNI name has a NUL inside"),
   }
}

#[doc(hidden)]
pub const fn joined_len(parts: &[&[u8]]) -> usize {
   let (mut len, mut index) = (0, 0);
   while index < parts.len() {
      len += parts[index].len();
      index += 1;
   }
   len
}

#[doc(hidden)]
pub const fn join<const LEN: usize>(parts: &[&[u8]]) -> [u8; LEN] {
   let mut out = [0; LEN];
   let (mut at, mut part) = (0, 0);
   while part < parts.len() {
      let mut index = 0;
      while index < parts[part].len() {
         out[at] = parts[part][index];
         at += 1;
         index += 1;
      }
      part += 1;
   }
   out
}

macro_rules! class {
   (@path [$($slashed:tt)*] [$($dotted:tt)*] [$package:ident :: $($rest:tt)+]) => {
      $crate::jvm::class!(@path
         [$($slashed)* stringify!($package), "/",]
         [$($dotted)* stringify!($package), ".",]
         [$($rest)+])
   };
   (@path [$($slashed:tt)*] [$($dotted:tt)*] [$class:ident . $($rest:tt)+]) => {
      $crate::jvm::class!(@path
         [$($slashed)* stringify!($class), "$",]
         [$($dotted)* stringify!($class), "$",]
         [$($rest)+])
   };
   (@path [$($slashed:tt)*] [$($dotted:tt)*] [$class:ident]) => {
      $crate::jvm::Class::new(
         concat!($($slashed)* stringify!($class), "\0"),
         concat!($($dotted)* stringify!($class), "\0"),
      )
   };
   ($($path:tt)+) => {
      $crate::jvm::class!(@path [] [] [$($path)+])
   };
}

pub const STRING: Class = class!(java::lang::String);
pub const CLASS: Class = class!(java::lang::Class);
pub const CLASS_LOADER: Class = class!(java::lang::ClassLoader);

macro_rules! signature {
   (($($args:tt)*) -> $($ret:tt)+) => {
      $crate::jvm::signature!(@type [b"(",] [$($args)* @close $($ret)+])
   };
   (@type [$($done:tt)*] []) => {
      const {
         const PARTS: &[&[u8]] = &[$($done)* b"\0"];
         const BYTES: [u8; $crate::jvm::joined_len(PARTS)] = $crate::jvm::join(PARTS);
         match ::core::ffi::CStr::from_bytes_with_nul(&BYTES) {
            Ok(signature) => signature,
            Err(_) => panic!("signature! has a NUL inside"),
         }
      }
   };
   (@type [$($done:tt)*] [, $($rest:tt)*]) => {
      $crate::jvm::signature!(@type [$($done)*] [$($rest)*])
   };
   (@type [$($done:tt)*] [@close $($rest:tt)*]) => {
      $crate::jvm::signature!(@type [$($done)* b")",] [$($rest)*])
   };
   (@type [$($done:tt)*] [[$($inner:tt)+] $($rest:tt)*]) => {
      $crate::jvm::signature!(@type [$($done)* b"[",] [$($inner)+ $($rest)*])
   };
   (@type [$($done:tt)*] [void $($rest:tt)*]) => {
      $crate::jvm::signature!(@type [$($done)* b"V",] [$($rest)*])
   };
   (@type [$($done:tt)*] [boolean $($rest:tt)*]) => {
      $crate::jvm::signature!(@type [$($done)* b"Z",] [$($rest)*])
   };
   (@type [$($done:tt)*] [byte $($rest:tt)*]) => {
      $crate::jvm::signature!(@type [$($done)* b"B",] [$($rest)*])
   };
   (@type [$($done:tt)*] [int $($rest:tt)*]) => {
      $crate::jvm::signature!(@type [$($done)* b"I",] [$($rest)*])
   };
   (@type [$($done:tt)*] [long $($rest:tt)*]) => {
      $crate::jvm::signature!(@type [$($done)* b"J",] [$($rest)*])
   };
   (@type [$($done:tt)*] [double $($rest:tt)*]) => {
      $crate::jvm::signature!(@type [$($done)* b"D",] [$($rest)*])
   };
   (@type [$($done:tt)*] [$class:ident $($rest:tt)*]) => {
      $crate::jvm::signature!(@type [$($done)* b"L", $class.slashed(), b";",] [$($rest)*])
   };
}

pub unsafe fn table(env: *mut JNIEnv) -> &'static JNINativeInterface__1_6 {
   SAVED.get().map_or_else(
      || unsafe { &(**env).v1_6 },
      |saved| &saved.0,
   )
}

pub fn vm() -> *mut JavaVM {
   type GetCreatedVms = unsafe extern "system" fn(*mut *mut JavaVM, jsize, *mut jsize) -> jint;
   static VM: AtomicPtr<JavaVM> = AtomicPtr::new(ptr::null_mut());

   let cached = VM.load(Ordering::Acquire);
   if !cached.is_null() {
      return cached;
   }

   unsafe {
      let mut symbol = libc::dlsym(libc::RTLD_DEFAULT, c"JNI_GetCreatedJavaVMs".as_ptr());
      if symbol.is_null() {
         let handle = libc::dlopen(c"libnativehelper.so".as_ptr(), libc::RTLD_NOW);
         if !handle.is_null() {
            symbol = libc::dlsym(handle, c"JNI_GetCreatedJavaVMs".as_ptr());
         }
      }
      if symbol.is_null() {
         symbol = art_symbol(b"JNI_GetCreatedJavaVMs");
         if symbol.is_null() {
            return ptr::null_mut();
         }
         log::info!("jvm: JNI_GetCreatedJavaVMs found in libart's symbol table");
      }

      let get_created = std::mem::transmute::<*mut c_void, GetCreatedVms>(symbol);
      let (mut vm, mut count) = (ptr::null_mut(), 0);
      if get_created(&raw mut vm, 1, &raw mut count) != JNI_OK || count < 1 {
         return ptr::null_mut();
      }
      VM.store(vm, Ordering::Release);
      vm
   }
}

fn art_symbol(name: &'static [u8]) -> *mut c_void {
   struct Search {
      name:  &'static [u8],
      found: Option<usize>,
   }

   unsafe extern "C" fn visit(
      info: *mut libc::dl_phdr_info,
      _size: usize,
      out: *mut c_void,
   ) -> c_int {
      let (info, search) = unsafe { (&*info, &mut *out.cast::<Search>()) };
      if info.dlpi_name.is_null()
         || !unsafe { CStr::from_ptr(info.dlpi_name) }
            .to_bytes()
            .ends_with(b"/libart.so")
      {
         return 0;
      }
      search.found = unsafe { dynamic_symbol(info, search.name) };
      1
   }

   let mut search = Search { name, found: None };
   unsafe { libc::dl_iterate_phdr(Some(visit), (&raw mut search).cast()) };
   search
      .found
      .map_or(ptr::null_mut(), |addr| addr as *mut c_void)
}

#[cfg(target_pointer_width = "64")]
#[repr(C)]
struct Sym {
   name:   u32,
   _info:  u8,
   _other: u8,
   shndx:  u16,
   value:  usize,
   _size:  u64,
}

#[cfg(target_pointer_width = "32")]
#[repr(C)]
struct Sym {
   name:   u32,
   value:  usize,
   _size:  u32,
   _info:  u8,
   _other: u8,
   shndx:  u16,
}

unsafe fn dynamic_symbol(info: &libc::dl_phdr_info, name: &[u8]) -> Option<usize> {
   const DT_NULL: isize = 0;
   const DT_HASH: isize = 4;
   const DT_STRTAB: isize = 5;
   const DT_SYMTAB: isize = 6;
   const DT_GNU_HASH: isize = 0x6FFF_FEF5;

   let bias = usize::try_from(info.dlpi_addr).ok()?;
   if info.dlpi_phdr.is_null() {
      return None;
   }
   let headers =
      unsafe { std::slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum)) };
   let dynamic = headers
      .iter()
      .find(|header| header.p_type == libc::PT_DYNAMIC)?;

   let (mut sysv, mut gnu, mut strings, mut symbols) = (0, 0, 0, 0);
   let mut entry = (bias + usize::try_from(dynamic.p_vaddr).ok()?) as *const [usize; 2];
   loop {
      let [tag, value] = unsafe { entry.read() };
      match tag.cast_signed() {
         DT_NULL => break,
         DT_HASH => sysv = bias + value,
         DT_GNU_HASH => gnu = bias + value,
         DT_STRTAB => strings = bias + value,
         DT_SYMTAB => symbols = bias + value,
         _ => {},
      }
      entry = unsafe { entry.add(1) };
   }
   if strings == 0 || symbols == 0 {
      return None;
   }

   let defined = |index: u32| {
      let (symbol, symbol_name) = unsafe {
         let symbol = &*(symbols as *const Sym).add(index as usize);
         (
            symbol,
            CStr::from_ptr((strings + symbol.name as usize) as *const c_char),
         )
      };
      (symbol.shndx != 0 && symbol.value != 0 && symbol_name.to_bytes() == name)
         .then(|| bias + symbol.value)
   };

   if gnu != 0 {
      let hash = name.iter().fold(5381u32, |hash, &byte| {
         hash.wrapping_mul(33).wrapping_add(u32::from(byte))
      });
      let table = gnu as *const u32;
      unsafe {
         let (bucket_count, first, bloom_words) = (*table, *table.add(1), *table.add(2));
         if bucket_count == 0 {
            return None;
         }
         let buckets = table.add(4 + bloom_words as usize * (size_of::<usize>() / 4));
         let chains = buckets.add(bucket_count as usize);
         let mut index = *buckets.add((hash % bucket_count) as usize);
         if index < first {
            return None;
         }
         loop {
            let chained = *chains.add((index - first) as usize);
            if chained | 1 == hash | 1
               && let Some(found) = defined(index)
            {
               return Some(found);
            }
            if chained & 1 != 0 {
               return None;
            }
            index += 1;
         }
      }
   }

   if sysv != 0 {
      let hash = name.iter().fold(0u32, |hash, &byte| {
         let hash = (hash << 4).wrapping_add(u32::from(byte));
         (hash ^ ((hash & 0xF000_0000) >> 24)) & 0x0FFF_FFFF
      });
      let table = sysv as *const u32;
      unsafe {
         let (bucket_count, chain_count) = (*table, *table.add(1));
         if bucket_count == 0 {
            return None;
         }
         let chains = table.add(2 + bucket_count as usize);
         let mut index = *table.add(2 + (hash % bucket_count) as usize);
         while index != 0 && index < chain_count {
            if let Some(found) = defined(index) {
               return Some(found);
            }
            index = *chains.add(index as usize);
         }
      }
   }
   None
}

pub fn on_thread_stack<R: Send>(work: impl FnOnce() -> R + Send) -> Option<R> {
   type Job = Box<dyn FnOnce() + Send>;
   static JOBS: Mutex<Option<mpsc::Sender<Job>>> = Mutex::new(None);

   if on_own_stack() {
      return Some(work());
   }
   let (done, result) = mpsc::sync_channel(1);
   let job: Box<dyn FnOnce() + Send + '_> = Box::new(move || {
      let _ = done.send(work());
   });
   let job = unsafe { mem::transmute::<Box<dyn FnOnce() + Send + '_>, Job>(job) };
   {
      let mut jobs = JOBS.lock().unwrap_or_else(PoisonError::into_inner);
      if jobs.is_none() {
         let (sender, receiver) = mpsc::channel::<Job>();
         let spawned = thread::Builder::new()
            .name("phoenix-jni".to_owned())
            .spawn(move || {
               for job in receiver {
                  let _ = panic::catch_unwind(AssertUnwindSafe(job));
               }
            });
         if let Err(err) = spawned {
            log::warn!("jni: no phoenix-jni thread: {err}");
            return None;
         }
         *jobs = Some(sender);
      }
      jobs.as_ref()?.send(job).ok()?;
   }
   result.recv().ok()
}

fn on_own_stack() -> bool {
   thread_local! {
      static BOUNDS: Option<(usize, usize)> = bounds().or_else(|| {
         static WARNED: Once = Once::new();
         WARNED.call_once(|| log::warn!("jni: unknown stack bounds, JNI goes through phoenix-jni"));
         None
      });
   }
   fn bounds() -> Option<(usize, usize)> {
      unsafe {
         let mut attr = mem::zeroed::<libc::pthread_attr_t>();
         if libc::pthread_getattr_np(libc::pthread_self(), &raw mut attr) != 0 {
            return None;
         }
         let (mut base, mut size) = (ptr::null_mut(), 0);
         let found = libc::pthread_attr_getstack(&raw const attr, &raw mut base, &raw mut size);
         libc::pthread_attr_destroy(&raw mut attr);
         (found == 0).then(|| (base as usize, base as usize + size))
      }
   }
   let marker = 0u8;
   let here = hint::black_box(&raw const marker) as usize;
   BOUNDS.with(|bounds| bounds.is_some_and(|(low, high)| (low..high).contains(&here)))
}

pub fn env() -> Option<*mut JNIEnv> {
   if !on_own_stack() {
      log::error!("jni: called off the thread's stack, wrap the call in on_thread_stack");
      return None;
   }
   let vm = vm();
   if vm.is_null() {
      return None;
   }
   let mut env = ptr::null_mut();
   unsafe {
      if ((**vm).v1_2.GetEnv)(vm, &raw mut env, JNI_VERSION_1_6) == JNI_OK {
         return Some(env.cast());
      }
      (((**vm).v1_2.AttachCurrentThread)(vm, &raw mut env, ptr::null_mut()) == JNI_OK)
         .then_some(env.cast())
   }
}

pub unsafe fn clear_exception(env: *mut JNIEnv) -> bool {
   unsafe {
      let pending = jni!(env, ExceptionCheck);
      if pending {
         jni!(env, ExceptionClear);
      }
      pending
   }
}

pub unsafe fn read_bytes(env: *mut JNIEnv, array: jbyteArray, limit: Option<jsize>) -> Vec<u8> {
   if array.is_null() {
      return Vec::new();
   }
   unsafe {
      let mut len = jni!(env, GetArrayLength, array).max(0);
      if let Some(limit) = limit
         && (0..len).contains(&limit)
      {
         len = limit;
      }
      let mut out = vec![0u8; usize::try_from(len).unwrap_or(0)];
      jni!(
         env,
         GetByteArrayRegion,
         array,
         0,
         len,
         out.as_mut_ptr().cast::<jbyte>()
      );
      out
   }
}

pub unsafe fn new_bytes(env: *mut JNIEnv, bytes: &[u8]) -> Option<(jbyteArray, jsize)> {
   let Ok(len) = jsize::try_from(bytes.len()) else {
      log::warn!(
         "jvm: a {} byte frame does not fit a Java array",
         bytes.len()
      );
      return None;
   };
   unsafe {
      let array = jni!(env, NewByteArray, len);
      if array.is_null() {
         clear_exception(env);
         log::warn!("jvm: could not allocate a {len} byte array");
         return None;
      }
      jni!(
         env,
         SetByteArrayRegion,
         array,
         0,
         len,
         bytes.as_ptr().cast::<jbyte>()
      );
      Some((array, len))
   }
}

pub unsafe fn read_string(env: *mut JNIEnv, string: jstring) -> Option<String> {
   if string.is_null() {
      return None;
   }
   unsafe {
      let chars = jni!(env, GetStringUTFChars, string, ptr::null_mut());
      if chars.is_null() {
         clear_exception(env);
         return None;
      }
      let owned = CStr::from_ptr(chars).to_string_lossy().into_owned();
      jni!(env, ReleaseStringUTFChars, string, chars);
      Some(owned)
   }
}

#[derive(Debug, flub::Error)]
pub enum JniError {
   #[error("no Java VM is running in this process")]
   NoVm,
   #[error("a query argument or the query holds a NUL byte")]
   Nul,
   #[error(transparent)]
   Missing(Missing),
}

impl From<Missing> for JniError {
   fn from(missing: Missing) -> Self {
      Self::Missing(missing)
   }
}

impl From<JniError> for phoenix_runtime::fetch::FetchError {
   fn from(err: JniError) -> Self {
      Self::Backend(Box::new(err))
   }
}

impl From<Missing> for phoenix_runtime::fetch::FetchError {
   fn from(missing: Missing) -> Self {
      JniError::Missing(missing).into()
   }
}

impl From<JniError> for phoenix_runtime::store::StoreError {
   fn from(err: JniError) -> Self {
      Self::Backend(Box::new(err))
   }
}

impl From<Missing> for phoenix_runtime::store::StoreError {
   fn from(missing: Missing) -> Self {
      JniError::Missing(missing).into()
   }
}

#[derive(Debug, flub::Error)]
#[error("this app has no {0}")]
pub struct Missing(String);

impl From<Missing> for String {
   fn from(missing: Missing) -> Self {
      missing.to_string()
   }
}

pub unsafe fn method(
   env: *mut JNIEnv,
   class: jclass,
   name: &CStr,
   signature: &CStr,
) -> Result<jmethodID, Missing> {
   let method = unsafe { jni!(env, GetMethodID, class, name.as_ptr(), signature.as_ptr()) };
   checked_method(env, method, name, signature)
}

pub unsafe fn static_method(
   env: *mut JNIEnv,
   class: jclass,
   name: &CStr,
   signature: &CStr,
) -> Result<jmethodID, Missing> {
   let method = unsafe {
      jni!(
         env,
         GetStaticMethodID,
         class,
         name.as_ptr(),
         signature.as_ptr()
      )
   };
   checked_method(env, method, name, signature)
}

fn checked_method(
   env: *mut JNIEnv,
   method: jmethodID,
   name: &CStr,
   signature: &CStr,
) -> Result<jmethodID, Missing> {
   if !method.is_null() {
      return Ok(method);
   }
   unsafe { clear_exception(env) };
   Err(Missing(format!(
      "method {}{}",
      name.to_string_lossy(),
      signature.to_string_lossy()
   )))
}

pub unsafe fn take_exception(env: *mut JNIEnv) -> Option<String> {
   unsafe {
      let thrown = jni!(env, ExceptionOccurred);
      jni!(env, ExceptionClear);
      if thrown.is_null() {
         return None;
      }
      let class = jni!(env, GetObjectClass, thrown);
      let to_string = method(env, class, c"toString", signature!(() -> STRING)).ok()?;
      let text = jni!(env, CallObjectMethodA, thrown, to_string, ptr::null());
      jni!(env, ExceptionClear);
      read_string(env, text)
   }
}

pub(crate) use class;
pub(crate) use jni;
pub(crate) use signature;
