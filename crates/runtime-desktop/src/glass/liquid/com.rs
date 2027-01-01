use std::{
   ffi::c_void,
   ptr::{
      NonNull,
      null_mut,
   },
};

use windows_sys::core::{
   GUID,
   HRESULT,
};

const QUERY: usize = 0;
const HOLD: usize = 1;
const LET_GO: usize = 2;

type Query = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type Count = unsafe extern "system" fn(*mut c_void) -> u32;

#[derive(Debug)]
pub struct Com(NonNull<c_void>);

macro_rules! ask {
   ($object:expr, $index:expr $(, $value:expr => $kind:ty)* ; $out:ty) => {{
      let object: &$crate::glass::liquid::com::Com = $object;
      let call = std::mem::transmute::<
         *const std::ffi::c_void,
         unsafe extern "system" fn(*mut std::ffi::c_void $(, $kind)*) -> $out,
      >(object.method($index));
      call(object.raw() $(, $value)*)
   }};
}

pub(super) use ask;

impl Com {
   pub fn made(make: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Self, HRESULT> {
      let mut raw = null_mut();
      let answer = make(&raw mut raw);
      NonNull::new(raw)
         .filter(|_| answer >= 0)
         .map(Self)
         .ok_or(answer)
   }

   pub unsafe fn held(raw: *mut c_void) -> Option<Self> {
      let object = Self(NonNull::new(raw)?);
      unsafe { ask!(&object, HOLD; u32) };
      Some(object)
   }

   pub const fn raw(&self) -> *mut c_void {
      self.0.as_ptr()
   }

   pub fn method(&self, index: usize) -> *const c_void {
      unsafe {
         self
            .raw()
            .cast::<*const *const c_void>()
            .read()
            .add(index)
            .read()
      }
   }

   pub fn cast(&self, id: &GUID) -> Option<Self> {
      let query: Query = unsafe { std::mem::transmute(self.method(QUERY)) };
      Self::made(|out| unsafe { query(self.raw(), id, out) }).ok()
   }
}

impl Drop for Com {
   fn drop(&mut self) {
      let let_go: Count = unsafe { std::mem::transmute(self.method(LET_GO)) };
      unsafe { let_go(self.raw()) };
   }
}
