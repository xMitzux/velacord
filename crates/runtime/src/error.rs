use std::{
   fmt,
   io,
   path::{
      Path,
      PathBuf,
   },
};

use phoenix_sigs::{
   LIBRARIES,
   registry,
};

use crate::{
   fetch::FetchError,
   wasm::WasmError,
};

#[derive(Debug, flub::Error)]
pub enum Error {
   #[error("the runtime has not started")]
   NotStarted,
   #[error("the runtime is already running")]
   AlreadyStarted,
   #[error("no loaded library is one of {LIBRARIES:?}")]
   NoTarget,
   #[error(transparent)]
   Hook(#[from] phoenix_hook::Error),
   #[error(transparent)]
   Registry(#[from] registry::Error),
   #[error("gateway handlers' success word: {0}")]
   OkWord(String),
   #[error("{event}: the registry slot held {found:#x}, the walk read {expected:#x}")]
   SwapConflict {
      found:    usize,
      expected: usize,
      event:    String,
   },

   #[error("{path}: {source}")]
   Io {
      #[source]
      source: io::Error,
      path:   PathBuf,
   },
   #[error(transparent)]
   Fetch(#[from] FetchError),
   #[error(transparent)]
   Wasm(#[source] WasmError),

   #[error("{url}: {problem}")]
   Link { url: String, problem: BadLink },
   #[error("{name}: {problem}")]
   NotAPlugin {
      name:    String,
      problem: NotAPlugin,
   },
   #[error("{name} was not installed, you chose Cancel")]
   Declined { name: String },

   #[error("{0}")]
   Unverified(String),
   #[error("{url}: SHA-256 {actual} is not the {expected} the repository lists")]
   HashMismatch {
      expected: String,
      actual:   String,
      url:      String,
   },
   #[error("update Velacord to {version} first, the site's plugins need it")]
   LoaderOutdated { version: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadLink {
   Unusable,
   GitHubPage,
}

impl fmt::Display for BadLink {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      f.write_str(match self {
         Self::Unusable => "link a .wasm file over https://, for example one on GitHub",
         Self::GitHubPage => "this GitHub page is not a file, link the plugin's .wasm file",
      })
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotAPlugin {
   OtherFile,
   WebPage,
}

impl fmt::Display for NotAPlugin {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      f.write_str(match self {
         Self::OtherFile => "plugin files are .wasm files",
         Self::WebPage => "the download is a web page, not a plugin",
      })
   }
}

pub(crate) fn io_error(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
   |source| {
      let path = path.to_owned();
      Error::Io { source, path }
   }
}
