use std::{
   ffi::c_void,
   ptr,
   sync::atomic::{
      AtomicU32,
      Ordering::{
         AcqRel,
         Relaxed,
      },
   },
};

use windows_sys::core::{
   GUID,
   HRESULT,
   HSTRING,
   IID_IUnknown,
   IUnknown_Vtbl,
};

#[link(name = "runtimeobject")]
unsafe extern "system" {
   fn RoInitialize(kind: i32) -> HRESULT;
   fn RoActivateInstance(class: HSTRING, object: *mut *mut c_void) -> HRESULT;
   fn RoGetActivationFactory(
      class: HSTRING,
      wanted: *const GUID,
      object: *mut *mut c_void,
   ) -> HRESULT;
   fn WindowsCreateString(units: *const u16, length: u32, text: *mut HSTRING) -> HRESULT;
   fn WindowsDeleteString(text: HSTRING) -> HRESULT;
   fn WindowsGetStringRawBuffer(text: HSTRING, length: *mut u32) -> *const u16;
}

macro_rules! call {
   ($object:expr, $place:expr $(, $value:expr => $kind:ty)*) => {{
      let method = std::mem::transmute::<
         *const std::ffi::c_void,
         unsafe extern "system" fn(*mut std::ffi::c_void $(, $kind)*) -> windows_sys::core::HRESULT,
      >($object.method($place));
      method($object.raw() $(, $value)*)
   }};
}
pub(super) use call;

const FOR_MANY_THREADS: i32 = 1;
const NO_INTERFACE: HRESULT = 0x8000_4002_u32.cast_signed();
const NO_POINTER: HRESULT = 0x8000_4003_u32.cast_signed();
const ANY_THREAD: GUID = GUID::from_u128(0x94EA2B94_E9CC_49E0_C0FF_EE64CA8F5B90);

#[derive(Debug)]
pub struct Failed(&'static str, HRESULT);

impl std::fmt::Display for Failed {
   fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      write!(out, "{} failed ({:#010X})", self.0, self.1)
   }
}

impl Failed {
   pub const fn at(step: &'static str) -> Self {
      Self(step, NO_POINTER)
   }
}

pub fn check(step: &'static str, code: HRESULT) -> Result<(), Failed> {
   if code < 0 {
      Err(Failed(step, code))
   } else {
      Ok(())
   }
}

pub fn made(
   step: &'static str,
   make: impl FnOnce(*mut *mut c_void) -> HRESULT,
) -> Result<Object, Failed> {
   let mut raw = ptr::null_mut();
   check(step, make(&raw mut raw))?;
   if raw.is_null() {
      Err(Failed::at(step))
   } else {
      Ok(Object(raw))
   }
}

pub fn start() -> Result<(), Failed> {
   check("RoInitialize", unsafe { RoInitialize(FOR_MANY_THREADS) })
}

pub struct Text(HSTRING);

impl Text {
   pub fn new(text: &str) -> Result<Self, Failed> {
      let units = text.encode_utf16().collect::<Vec<_>>();
      let mut made = Self(ptr::null_mut());
      check("WindowsCreateString", unsafe {
         WindowsCreateString(units.as_ptr(), units.len() as u32, &raw mut made.0)
      })?;
      Ok(made)
   }

   pub const fn raw(&self) -> HSTRING {
      self.0
   }

   pub const fn place(&mut self) -> *mut HSTRING {
      &raw mut self.0
   }
}

impl std::fmt::Display for Text {
   fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      let mut length = 0;
      unsafe {
         let units = WindowsGetStringRawBuffer(self.0, &raw mut length);
         if units.is_null() {
            return Ok(());
         }
         let units = std::slice::from_raw_parts(units, length as usize);
         out.write_str(&String::from_utf16_lossy(units))
      }
   }
}

impl Drop for Text {
   fn drop(&mut self) {
      unsafe { WindowsDeleteString(self.0) };
   }
}

pub struct Object(*mut c_void);

impl Object {
   pub fn new(class: &str) -> Result<Self, Failed> {
      let class = Text::new(class)?;
      made("RoActivateInstance", |out| unsafe {
         RoActivateInstance(class.raw(), out)
      })
   }

   pub fn factory(class: &str, wanted: &GUID) -> Result<Self, Failed> {
      let class = Text::new(class)?;
      made("RoGetActivationFactory", |out| unsafe {
         RoGetActivationFactory(class.raw(), wanted, out)
      })
   }

   pub const fn raw(&self) -> *mut c_void {
      self.0
   }

   pub unsafe fn borrowed(raw: *mut c_void) -> Option<std::mem::ManuallyDrop<Self>> {
      (!raw.is_null()).then(|| std::mem::ManuallyDrop::new(Self(raw)))
   }

   pub unsafe fn method(&self, place: usize) -> *const c_void {
      unsafe { *(*self.0.cast::<*const *const c_void>()).add(place) }
   }

   fn basics(&self) -> &IUnknown_Vtbl {
      unsafe { &**self.0.cast::<*const IUnknown_Vtbl>() }
   }

   pub fn wanted_as(&self, wanted: &GUID) -> Result<Self, Failed> {
      made("QueryInterface", |out| unsafe {
         (self.basics().QueryInterface)(self.0, wanted, out)
      })
   }

   pub fn set_text(&self, step: &'static str, place: usize, text: &str) -> Result<(), Failed> {
      let text = Text::new(text)?;
      check(step, unsafe { call!(self, place, text.raw() => HSTRING) })
   }
}

impl Drop for Object {
   fn drop(&mut self) {
      unsafe { (self.basics().Release)(self.0) };
   }
}

#[repr(C)]
struct Listener {
   methods: &'static Methods,
   owners:  AtomicU32,
   event:   GUID,
   run:     Box<dyn Fn(*mut c_void) + Send + Sync>,
}

#[repr(C)]
struct Methods {
   basics: IUnknown_Vtbl,
   invoke: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT,
}

static METHODS: Methods = Methods {
   basics: IUnknown_Vtbl {
      QueryInterface: query,
      AddRef:         add_owner,
      Release:        drop_owner,
   },
   invoke,
};

pub fn listener(event: GUID, run: impl Fn(*mut c_void) + Send + Sync + 'static) -> Object {
   let listener = Listener {
      methods: &METHODS,
      owners: AtomicU32::new(1),
      event,
      run: Box::new(run),
   };
   Object(Box::into_raw(Box::new(listener)).cast())
}

fn same(one: &GUID, other: &GUID) -> bool {
   (one.data1, one.data2, one.data3, one.data4)
      == (other.data1, other.data2, other.data3, other.data4)
}

unsafe extern "system" fn query(
   this: *mut c_void,
   wanted: *const GUID,
   out: *mut *mut c_void,
) -> HRESULT {
   if wanted.is_null() || out.is_null() {
      return NO_POINTER;
   }
   unsafe {
      let event = (*this.cast::<Listener>()).event;
      let known = [IID_IUnknown, ANY_THREAD, event]
         .iter()
         .any(|known| same(known, &*wanted));
      *out = if known { this } else { ptr::null_mut() };
      if !known {
         return NO_INTERFACE;
      }
      add_owner(this);
   }
   0
}

unsafe extern "system" fn add_owner(this: *mut c_void) -> u32 {
   unsafe { (*this.cast::<Listener>()).owners.fetch_add(1, Relaxed) + 1 }
}

unsafe extern "system" fn drop_owner(this: *mut c_void) -> u32 {
   let this = this.cast::<Listener>();
   unsafe {
      let left = (*this).owners.fetch_sub(1, AcqRel) - 1;
      if left == 0 {
         drop(Box::from_raw(this));
      }
      left
   }
}

unsafe extern "system" fn invoke(
   this: *mut c_void,
   _sender: *mut c_void,
   event: *mut c_void,
) -> HRESULT {
   let run = unsafe { &(*this.cast::<Listener>()).run };
   let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(event)));
   if done.is_err() {
      log::warn!("notifications: the click handler stopped early");
   }
   0
}
