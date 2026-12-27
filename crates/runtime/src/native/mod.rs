mod abi;
mod consent;
mod drawing;
mod libraries;
mod os;
mod places;

use std::{
   path::PathBuf,
   sync::OnceLock,
};

pub use abi::{
   ABI_VERSION,
   Api,
   Call,
   DrawCallback,
   Reply,
};
pub(crate) use consent::{
   allowed,
   pin,
};
pub use consent::{
   ask_again,
   declined,
   forget,
   grant,
};
pub use drawing::{
   Backdrop,
   backdrop,
   draw,
};
pub(crate) use libraries::{
   call,
   load,
};
pub use libraries::{
   load_early,
   unload,
};

static EARLY_HOME: OnceLock<PathBuf> = OnceLock::new();

fn home() -> Option<&'static PathBuf> {
   let running = crate::state().map(|state| &state.home);
   running.or_else(|| EARLY_HOME.get())
}

fn in_home(name: &str) -> Option<PathBuf> {
   home().map(|home| home.join(name))
}
