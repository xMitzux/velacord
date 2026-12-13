use std::ffi::c_void;

#[cfg(feature = "file")] pub mod file;
pub mod index;
#[cfg(desktop_locators)]
pub mod layout;
pub mod ios;
pub mod locate;
pub mod registry;

pub type Found<T> = Result<T, String>;

pub const SOURCE: &str = env!("PHOENIX_SIGS_SOURCE");

fn one<T: Copy>(what: &str, found: &[T]) -> Found<T> {
   match found {
      [only] => Ok(*only),
      _ => Err(format!("{what} matched {} times", found.len())),
   }
}

#[cfg(desktop_locators)]
fn only<T: Copy + Ord>(mut found: Vec<T>, what: &str) -> Found<T> {
   found.sort_unstable();
   found.dedup();
   one(what, &found)
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct StaffField {
   pub tag:   usize,
   pub value: usize,
}

#[cfg(not(any(
   target_os = "windows",
   target_os = "ios",
   target_os = "macos",
   target_os = "linux"
)))]
pub const LIBRARIES: &[&str] = &["libapp.so", "liblibdiscord_wasm_host.so", "libstand_in.so"];
#[cfg(target_os = "linux")]
pub const LIBRARIES: &[&str] = &["discord-phoenix", "DiscordDevelopment", "libstand_in.so"];
#[cfg(target_os = "ios")]
pub const LIBRARIES: &[&str] = &["PhoenixFatClient"];
#[cfg(target_os = "macos")]
pub const LIBRARIES: &[&str] = &["Discord", "Discord Development", "libstand_in.dylib"];
#[cfg(target_os = "windows")]
pub const LIBRARIES: &[&str] = &["Discord.exe", "DiscordDevelopment.exe", "stand_in.dll"];

#[cfg(target_os = "linux")]
pub const CLIENTS: &[&str] = &["discord-phoenix", "DiscordDevelopment"];
#[cfg(target_os = "macos")]
pub const CLIENTS: &[&str] = &["Discord", "Discord Development"];

pub const MACOS_REEXEC: &str = "DISCORD_DESKTOP_MALLOC_REEXEC";

pub const MACOS_MALLOC: &str = "MallocNanoZone";

pub const PLUGIN_BUNDLE: &str = "libplm.plugins.so";

pub const WASM_SUFFIX: &str = ".wasm";

pub const GATEWAY_HANDLER_FIELD: usize = 2 * size_of::<usize>();

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawStr {
   pub ptr: *const u8,
   pub len: usize,
}

#[cfg(not(target_arch = "arm"))]
pub const REST_WORDS: usize = 4;
#[cfg(target_arch = "arm")]
pub const REST_WORDS: usize = 0;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GatewayEvent {
   pub name: RawStr,
   pub data: RawStr,
   pub rest: [u64; REST_WORDS],
}

#[cfg(any(
   target_os = "windows",
   target_os = "macos",
   target_os = "linux"
))]
pub const RESULT_WORDS: usize = 12;
#[cfg(not(any(
   target_os = "windows",
   target_os = "macos",
   target_os = "linux"
)))]
pub const RESULT_WORDS: usize = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HandlerResult(pub [usize; RESULT_WORDS]);

impl HandlerResult {
   #[must_use]
   pub const fn ok(ok: usize) -> Self {
      let mut words = [0; RESULT_WORDS];
      words[0] = ok;
      Self(words)
   }

   #[must_use]
   pub const fn is(&self, ok: usize) -> bool {
      self.0[0] == ok
   }
}

pub type GatewayHandler =
   unsafe extern "C" fn(*mut c_void, *const GatewayEvent, *mut c_void) -> HandlerResult;

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn handler_result_abi_matches_target() {
      #[cfg(any(
         target_os = "windows",
         target_os = "macos",
         target_os = "linux"
      ))]
      assert_eq!(size_of::<HandlerResult>(), 96);
      #[cfg(all(
         target_pointer_width = "64",
         not(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "linux"
         ))
      ))]
      assert_eq!(size_of::<HandlerResult>(), 32);
      #[cfg(target_arch = "arm")]
      assert_eq!(size_of::<HandlerResult>(), 16);
   }
}
