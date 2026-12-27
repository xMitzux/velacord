pub mod arm64;
mod exec;
mod functions;
pub mod image;
mod inline;
mod memory;
mod parallel;
mod patch;
pub mod pattern;
mod process;
mod search;
pub mod sorted;
pub mod x86;

use std::io;

pub use inline::{
   Inline,
   Observed,
};

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("ShadowHook did not start: {reason}")]
   Start { reason: String },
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
