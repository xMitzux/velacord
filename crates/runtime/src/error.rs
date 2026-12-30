use std::{
   io,
   path::{
      Path,
      PathBuf,
   },
};

use phoenix_sigs::registry;

use crate::{
   fetch::FetchTrouble,
   wasm::WasmError,
};

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("Velacord's core isn't running yet")]
   NotStarted,
   #[error("Velacord's runtime was started before")]
   AlreadyStarted,
   #[error(transparent)]
   Hook(#[from] phoenix_hook::Error),
   #[error(transparent)]
   Registry(#[from] registry::Error),
   #[error("{path}: {source}")]
   Io {
      #[source]
      source: io::Error,
      path:   PathBuf,
   },
   #[error(transparent)]
   Fetch(#[from] FetchTrouble),
   #[error(transparent)]
   Wasm(#[from] WasmError),
   #[error("{what}: {why}")]
   Refused { what: String, why: Refusal },
   #[error("{name} was not installed, you chose Cancel")]
   Declined { name: String },
   #[error("{0}")]
   Other(String),
}

impl From<String> for Error {
   fn from(problem: String) -> Self {
      Self::Other(problem)
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, flub::Error)]
pub enum Refusal {
   #[error("link a .wasm file over https://, for example one on GitHub")]
   BadLink,
   #[error("that's a page on GitHub, use the link of the plugin's .wasm file instead")]
   GitHubPage,
   #[error("a plugin has to be a .wasm file")]
   OtherFile,
   #[error("this link leads to a web page and not to a plugin")]
   WebPage,
}

impl Refusal {
   pub(crate) fn of(self, what: &str) -> Error {
      let what = what.to_owned();
      Error::Refused { what, why: self }
   }
}

pub(crate) fn io_error(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
   |source| {
      let path = path.to_owned();
      Error::Io { source, path }
   }
}
