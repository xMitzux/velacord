use std::ffi::c_void;

pub mod locate;
pub mod pick;

#[cfg(feature = "file")] pub mod file;
pub mod index;
pub mod layout;
pub mod registry;

use pick::Pick as _;

pub const SOURCE: &str = env!("PHOENIX_SIGS_SOURCE");

pub type Found<T> = Result<T, String>;

const PROGRAMS: [&str; 2] = if cfg!(windows) {
   ["Discord.exe", "DiscordDevelopment.exe"]
} else if cfg!(target_os = "macos") {
   ["Discord", "Discord Development"]
} else {
   ["discord-phoenix", "DiscordDevelopment"]
};

const STAND_IN: &str = if cfg!(windows) {
   "stand_in.dll"
} else if cfg!(target_os = "macos") {
   "libstand_in.dylib"
} else {
   "libstand_in.so"
};

pub const CLIENTS: &[&str] = &PROGRAMS;
pub const LIBRARIES: &[&str] = &[PROGRAMS[0], PROGRAMS[1], STAND_IN];
pub const MACOS_MALLOC: &str = "MallocNanoZone";
pub const MACOS_REEXEC: &str = "DISCORD_DESKTOP_MALLOC_REEXEC";
pub const PLUGIN_BUNDLE: &str = "libplm.plugins.so";
pub const WASM_SUFFIX: &str = ".wasm";

pub const GATEWAY_HANDLER_FIELD: usize = size_of::<RawText>();
pub const RESULT_WORDS: usize = 12;
pub const REST_WORDS: usize = 4;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct StaffSpot {
   pub tag:   usize,
   pub value: usize,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct RawText {
   pub ptr: *const u8,
   pub len: usize,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct RawEvent {
   pub name: RawText,
   pub data: RawText,
   pub rest: [u64; REST_WORDS],
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct HandlerResult(pub [usize; RESULT_WORDS]);

pub type GatewayHandler =
   unsafe extern "C" fn(*mut c_void, *const RawEvent, *mut c_void) -> HandlerResult;

impl HandlerResult {
   #[must_use]
   pub const fn ok(word: usize) -> Self {
      let mut result = Self([0; RESULT_WORDS]);
      result.0[0] = word;
      result
   }

   #[must_use]
   pub const fn is(&self, word: usize) -> bool {
      let Self([first, ..]) = self;
      *first == word
   }
}

pub fn distinct<T: Ord>(list: &mut Vec<T>) {
   list.sort_unstable();
   list.dedup();
}

fn one<T: Copy>(what: &str, found: &[T]) -> Found<T> {
   found.iter().copied().single(what)
}

fn only<T: Copy + Ord>(found: Vec<T>, what: &str) -> Found<T> {
   found.into_iter().agreed(what)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_result_is_as_large_as_discords() {
      assert_eq!(size_of::<HandlerResult>(), 96);
   }

   #[test]
   fn a_result_starts_with_its_word() {
      let result = HandlerResult::ok(7);
      assert!(result.is(7) && !result.is(0));
      assert_eq!(result.0[1..], [0; RESULT_WORDS - 1]);
   }
}
