use std::{
   ffi::c_void,
   ptr::NonNull,
};

#[cfg_attr(target_arch = "wasm32", allow(dead_code, unused_imports))]
pub mod arm64;
pub mod image;
pub mod pattern;
pub mod sorted;
#[cfg(any(
   all(target_os = "android", any(target_arch = "aarch64", target_arch = "arm")),
   x86_desktop,
   arm64_desktop,
))]
pub mod shadowhook;
#[cfg(all(target_os = "ios", target_arch = "aarch64"))]
pub mod ellekit;
#[cfg(desktop_locators)]
pub mod x86;

#[cfg(any(
   all(target_os = "android", any(target_arch = "aarch64", target_arch = "arm")),
   x86_desktop,
   arm64_desktop,
))]
pub type Inline = shadowhook::ShadowHook;
#[cfg(all(target_os = "ios", target_arch = "aarch64"))]
pub type Inline = ellekit::ElleKit;

#[cfg(any(
   x86_desktop,
   all(any(target_os = "macos", windows), target_arch = "aarch64")
))]
pub struct Observed {
   addr: usize,
   hook: Inline,
}

#[cfg(any(
   x86_desktop,
   all(any(target_os = "macos", windows), target_arch = "aarch64")
))]
impl Observed {
   #[must_use]
   pub const fn addr(&self) -> usize {
      self.addr
   }

   pub unsafe fn remove(self) -> Result<(), Error> {
      unsafe { self.hook.detach() }
   }
}

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("{backend} failed to initialize: {message}")]
   Init {
      backend: &'static str,
      message: String,
   },
   #[error("{backend} could not hook {target:#x}: {message}")]
   Attach {
      backend: &'static str,
      target:  usize,
      message: String,
   },
   #[error("{backend} could not unhook {target:#x}: {message}")]
   Detach {
      backend: &'static str,
      target:  usize,
      message: String,
   },
   #[error("{addr:#x} is not in any mapping")]
   Unmapped { addr: usize },
   #[error("mprotect {addr:#x}")]
   Protect {
      addr:   usize,
      #[source]
      source: std::io::Error,
   },
}

pub trait Hook: Sized + Send + Sync {
   unsafe fn attach(target: NonNull<c_void>, detour: NonNull<c_void>) -> Result<Self, Error>;

   fn original(&self) -> NonNull<c_void>;

   unsafe fn detach(self) -> Result<(), Error>;
}
