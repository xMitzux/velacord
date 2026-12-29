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
   #[error("could not hook {target:#x}: {reason}")]
   Attach { target: usize, reason: String },
   #[error("could not unhook {target:#x}: {reason}")]
   Detach { target: usize, reason: String },
   #[error("{addr:#x} is not in any mapping")]
   Unmapped { addr: usize },
   #[error("the page at {addr:#x} stays locked")]
   Protect {
      addr:   usize,
      #[source]
      source: io::Error,
   },
}
