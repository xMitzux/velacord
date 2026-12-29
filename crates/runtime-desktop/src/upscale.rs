use std::sync::{
   OnceLock,
   atomic::{
      AtomicU8,
      Ordering,
   },
};

use phoenix_hook::image::Image;

type ModeFn = unsafe extern "C" fn(*const usize, u32) -> u8;
type RenewFn = unsafe extern "C" fn(*const usize, u32);
type PlatformFn = unsafe extern "C" fn() -> u8;

const UNTOUCHED: u8 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Upscaler {
   AnyCard = 1,
   Nvidia  = 3,
}

struct Calls {
   mode:     ModeFn,
   renew:    RenewFn,
   platform: PlatformFn,
}

static CALLS: OnceLock<Calls> = OnceLock::new();
static WANTED: AtomicU8 = AtomicU8::new(UNTOUCHED);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::STREAM_UPSCALE.get(ix) {
      Ok(found) => found,
      Err(err) => return log::warn!("sharper streams: {err}"),
   };
   let hooked = unsafe {
      crate::hook::<ModeFn>(
         image,
         found.mode,
         mode as *const () as usize,
         "sharper streams",
      )
   };
   if let Some(original) = hooked {
      let _ = CALLS.set(unsafe {
         Calls {
            mode:     original,
            renew:    std::mem::transmute::<usize, RenewFn>(found.refresh),
            platform: std::mem::transmute::<usize, PlatformFn>(found.platform),
         }
      });
   }
}

pub fn ready() -> bool {
   CALLS.get().is_some()
}

pub fn set(upscaler: Option<Upscaler>) {
   let wanted = upscaler.map_or(UNTOUCHED, |upscaler| upscaler as u8);
   if WANTED.swap(wanted, Ordering::AcqRel) == wanted {
      return;
   }
   let Some(calls) = CALLS.get() else {
      return;
   };
   #[cfg(any(windows, target_os = "linux"))]
   let clients = crate::client_commands::live_clients();
   #[cfg(not(any(windows, target_os = "linux")))]
   let clients: [usize; 0] = [];
   for arc in &clients {
      unsafe { (calls.renew)(arc, (calls.platform)().into()) };
   }
   log::info!(
      "sharper streams: mode {wanted} for {} clients",
      clients.len()
   );
}

extern "C" fn mode(client: *const usize, platform: u32) -> u8 {
   match WANTED.load(Ordering::Acquire) {
      UNTOUCHED => unsafe { (CALLS.wait().mode)(client, platform) },
      wanted => wanted,
   }
}
