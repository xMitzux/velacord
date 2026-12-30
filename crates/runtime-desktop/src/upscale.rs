use std::sync::atomic::{
   AtomicU8,
   Ordering,
};

use phoenix_hook::image::Image;

use crate::{
   detour::Original,
   located::{
      LazyMap,
      OrWarn,
      STREAM_UPSCALE,
   },
};

type ModeCall = unsafe extern "C" fn(*const usize, u32) -> u8;
type RenewCall = unsafe extern "C" fn(*const usize, u32);
type PlatformCall = unsafe extern "C" fn() -> u8;

const UNTOUCHED: u8 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Upscaler {
   AnyCard = 1,
   Nvidia  = 3,
}

static MODE: Original<ModeCall> = Original::new();
static RENEW: Original<RenewCall> = Original::new();
static PLATFORM: Original<PlatformCall> = Original::new();
static WANTED: AtomicU8 = AtomicU8::new(UNTOUCHED);

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = STREAM_UPSCALE.get(ix).or_warn("sharper streams", "");
   if let Some(found) = found
      && unsafe { MODE.at_entry(image, found.mode, mode, "sharper streams") }
   {
      PLATFORM.point_at(found.platform);
      RENEW.point_at(found.refresh);
   }
}

pub fn ready() -> bool {
   RENEW.is_hooked()
}

pub fn set(upscaler: Option<Upscaler>) {
   let wanted = upscaler.map_or(UNTOUCHED, |upscaler| upscaler as u8);
   if WANTED.swap(wanted, Ordering::AcqRel) == wanted {
      return;
   }
   let (Some(renew), Some(platform)) = (RENEW.known(), PLATFORM.known()) else {
      return;
   };
   #[cfg(any(windows, target_os = "linux"))]
   let clients = crate::client_commands::live_clients();
   #[cfg(not(any(windows, target_os = "linux")))]
   let clients: [usize; 0] = [];
   for arc in &clients {
      unsafe { renew(arc, platform().into()) };
   }
   log::info!(
      "sharper streams: mode {wanted} for {} clients",
      clients.len()
   );
}

unsafe extern "C" fn mode(client: *const usize, platform: u32) -> u8 {
   match WANTED.load(Ordering::Acquire) {
      UNTOUCHED => unsafe { MODE.function()(client, platform) },
      wanted => wanted,
   }
}
