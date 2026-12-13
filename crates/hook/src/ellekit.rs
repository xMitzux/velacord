use std::{
   ffi::c_void,
   mem,
   ptr::{
      self,
      NonNull,
   },
   sync::OnceLock,
};

use crate::{
   Error,
   Hook,
};

type MsHookFunction = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut *mut c_void);

type MsHookMemory = unsafe extern "C" fn(*mut c_void, *const u8, usize);

#[derive(Clone, Copy)]
struct Api {
   hook:   MsHookFunction,
   memory: Option<MsHookMemory>,
}

pub struct ElleKit {
   target:   usize,
   original: NonNull<c_void>,
}

unsafe impl Send for ElleKit {}
unsafe impl Sync for ElleKit {}

fn api() -> Option<Api> {
   static API: OnceLock<Api> = OnceLock::new();
   if let Some(api) = API.get() {
      return Some(*api);
   }
   let api = resolve()?;
   let _ = API.set(api);
   Some(api)
}

fn resolve() -> Option<Api> {
   let (mut hook, mut memory) = unsafe {
      (
         libc::dlsym(libc::RTLD_DEFAULT, c"MSHookFunction".as_ptr()),
         libc::dlsym(libc::RTLD_DEFAULT, c"MSHookMemory".as_ptr()),
      )
   };
   for path in [
      c"/var/jb/usr/lib/libellekit.dylib",
      c"/usr/lib/libellekit.dylib",
   ] {
      if !hook.is_null() && !memory.is_null() {
         break;
      }
      let library = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW) };
      if library.is_null() {
         continue;
      }
      if hook.is_null() {
         hook = unsafe { libc::dlsym(library, c"MSHookFunction".as_ptr()) };
      }
      if memory.is_null() {
         memory = unsafe { libc::dlsym(library, c"MSHookMemory".as_ptr()) };
      }
   }
   if hook.is_null() {
      return None;
   }
   Some(Api {
      hook:   unsafe { mem::transmute::<*mut c_void, MsHookFunction>(hook) },
      memory: if memory.is_null() {
         None
      } else {
         Some(unsafe { mem::transmute::<*mut c_void, MsHookMemory>(memory) })
      },
   })
}

impl Hook for ElleKit {
   unsafe fn attach(target: NonNull<c_void>, detour: NonNull<c_void>) -> Result<Self, Error> {
      let api = api().ok_or_else(|| Error::Init {
         backend: "ellekit",
         message: "MSHookFunction is not loaded, so this device is not jailbroken with ElleKit"
            .to_owned(),
      })?;
      let at = target.addr().get();
      let first = unsafe { (at as *const [u8; 4]).read() };
      let mut original = ptr::null_mut();
      unsafe { (api.hook)(target.as_ptr(), detour.as_ptr(), &raw mut original) };
      let Some(original) = NonNull::new(original) else {
         if let Some(memory) = api.memory {
            unsafe { memory(target.as_ptr(), first.as_ptr(), first.len()) };
         }
         return Err(Error::Attach {
            backend: "ellekit",
            target:  at,
            message: "the hook was refused".to_owned(),
         });
      };
      Ok(Self {
         target: at,
         original,
      })
   }

   fn original(&self) -> NonNull<c_void> {
      self.original
   }

   unsafe fn detach(self) -> Result<(), Error> {
      Err(Error::Detach {
         backend: "ellekit",
         target:  self.target,
         message: "ElleKit cannot unhook".to_owned(),
      })
   }
}
