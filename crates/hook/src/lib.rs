pub mod arm64;
mod exec;
mod functions;
pub mod image;
mod inline;
mod memory;
pub mod opening;
mod parallel;
mod patch;
pub mod pattern;
mod process;
mod search;
pub mod sorted;
mod words;
pub mod x86;

use std::io;

pub use inline::{
   Inline,
   HookWatch,
   together,
};

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("{target:#x} can't be followed: {reason}")]
   Attach { target: usize, reason: String },
   #[error("{target:#x} can't be let go: {reason}")]
   Detach { target: usize, reason: String },
   #[error("no mapping holds {addr:#x}")]
   Unmapped { addr: usize },
   #[error("the page at {addr:#x} stays locked")]
   Protect {
      addr:   usize,
      #[source]
      source: io::Error,
   },
}
