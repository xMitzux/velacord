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
pub const MAC_MALLOC: &str = "MallocNanoZone";
pub const MAC_RESTART: &str = "DISCORD_DESKTOP_MALLOC_REEXEC";
pub const PLUGIN_KIND: &str = "libplm.plugins.so";
pub const WASM_ENDING: &str = ".wasm";

pub const HANDLER_PLACE: usize = size_of::<RawText>();
pub const ANSWER_WORDS: usize = 12;
pub const REST_SPACE: usize = 4;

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
   pub rest: [u64; REST_SPACE],
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct HandlerAnswer(pub [usize; ANSWER_WORDS]);

pub type EventHandler =
   unsafe extern "C" fn(*mut c_void, *const RawEvent, *mut c_void) -> HandlerAnswer;

impl HandlerAnswer {
   #[must_use]
   pub const fn ok(word: usize) -> Self {
      let mut result = Self([0; ANSWER_WORDS]);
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
      assert_eq!(size_of::<HandlerAnswer>(), 96);
   }

   #[test]
   fn a_result_starts_with_its_word() {
      let result = HandlerAnswer::ok(7);
      assert!(result.is(7) && !result.is(0));
      assert_eq!(result.0[1..], [0; ANSWER_WORDS - 1]);
   }
}
