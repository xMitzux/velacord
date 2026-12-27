use std::ffi::{
   CStr,
   CString,
   c_char,
   c_void,
};

pub type Id = *mut c_void;
pub type Sel = *const c_void;

pub const NOTHING: Id = std::ptr::null_mut();

#[link(name = "objc")]
unsafe extern "C" {
   pub fn objc_msgSend();
   fn objc_getClass(name: *const c_char) -> Id;
   fn sel_registerName(name: *const c_char) -> Sel;
   fn objc_allocateClassPair(parent: Id, name: *const c_char, extra: usize) -> Id;
   fn objc_registerClassPair(class: Id);
   fn class_addMethod(class: Id, name: Sel, code: *const c_void, types: *const c_char) -> bool;
}

unsafe extern "C" {
   static _dispatch_main_q: c_void;
   fn dispatch_async_f(
      queue: *const c_void,
      context: *mut c_void,
      work: extern "C" fn(*mut c_void),
   );
   fn pthread_main_np() -> i32;
}

pub fn class(name: &CStr) -> Id {
   unsafe { objc_getClass(name.as_ptr()) }
}

pub fn selector(name: &CStr) -> Sel {
   unsafe { sel_registerName(name.as_ptr()) }
}

macro_rules! tell {
   ($object:expr, $name:expr $(, $value:expr => $kind:ty)* ; $answer:ty) => {{
      let send = std::mem::transmute::<
         unsafe extern "C" fn(),
         unsafe extern "C" fn($crate::system::objc::Id, $crate::system::objc::Sel $(, $kind)*) -> $answer,
      >($crate::system::objc::objc_msgSend);
      send($object, $crate::system::objc::selector($name) $(, $value)*)
   }};
}
pub(super) use tell;

pub fn string(text: &str) -> Id {
   let plain = text.replace('\0', "");
   let text = CString::new(plain).unwrap_or_default();
   unsafe {
      tell!(class(c"NSString"), c"stringWithUTF8String:", text.as_ptr() => *const c_char; Id)
   }
}

pub unsafe fn text_of(string: Id) -> Option<String> {
   if string.is_null() {
      return None;
   }
   unsafe {
      let letters = tell!(string, c"UTF8String"; *const c_char);
      if letters.is_null() {
         return None;
      }
      CStr::from_ptr(letters).to_str().ok().map(str::to_owned)
   }
}

pub fn app() -> Id {
   unsafe { tell!(class(c"NSApplication"), c"sharedApplication"; Id) }
}

pub fn object_with(name: &CStr, method: &CStr, code: extern "C" fn(Id, Sel, Id)) -> Id {
   unsafe {
      let mut kind = class(name);
      if kind.is_null() {
         kind = objc_allocateClassPair(class(c"NSObject"), name.as_ptr(), 0);
         if kind.is_null() {
            return NOTHING;
         }
         class_addMethod(
            kind,
            selector(method),
            code as *const c_void,
            c"v@:@".as_ptr(),
         );
         objc_registerClassPair(kind);
      }
      tell!(tell!(kind, c"alloc"; Id), c"init"; Id)
   }
}

pub fn on_main(work: impl FnOnce() + Send + 'static) {
   type Work = Box<dyn FnOnce() + Send>;

   extern "C" fn run(work: *mut c_void) {
      let work = unsafe { Box::from_raw(work.cast::<Work>()) };
      work();
   }

   let work: Work = Box::new(work);
   let work = Box::into_raw(Box::new(work));
   unsafe { dispatch_async_f(&raw const _dispatch_main_q, work.cast(), run) };
}

pub fn from_main<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
   if unsafe { pthread_main_np() } != 0 {
      return Some(work());
   }
   let (answer, answered) = std::sync::mpsc::channel();
   on_main(move || {
      if answer.send(work()).is_err() {
         log::debug!("desktop ui: nobody waited for the main thread");
      }
   });
   answered.recv().ok()
}
