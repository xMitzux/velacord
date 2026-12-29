use std::path::{
   Path,
   PathBuf,
};

use super::{
   WasmError,
   code::{
      Print,
      threads,
   },
   manifest::{
      Manifest,
      grants_of,
   },
};
use crate::permissions::Permissions;

const MOST_READERS: usize = 8;

pub(super) struct Found {
   pub(super) print:    Print,
   pub(super) size:     usize,
   pub(super) manifest: Result<Manifest, WasmError>,
   pub(super) grants:   Result<Permissions, WasmError>,
   pub(super) file:     Option<PathBuf>,
}

impl Found {
   pub(super) fn new(name: &str, bytes: &[u8], file: Option<PathBuf>) -> Self {
      Self {
         print: Print::of(bytes),
         size: bytes.len(),
         manifest: Manifest::checked(name, bytes),
         grants: grants_of(name, bytes),
         file,
      }
   }

   pub(super) const fn is_outdated(&self) -> bool {
      matches!(self.grants, Err(WasmError::Outdated { .. }))
   }
}

fn plugin_file(path: PathBuf) -> Option<(String, PathBuf)> {
   let name = path
      .file_name()?
      .to_str()?
      .strip_suffix(".wasm")?
      .to_owned();
   (!name.is_empty()).then_some((name, path))
}

pub(super) fn in_folder(folder: &Path) -> Vec<(String, std::io::Result<Found>)> {
   let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
   let files = entries
      .filter_map(|entry| plugin_file(entry.path()))
      .collect::<Vec<_>>();
   crate::parallel::map(&files, threads(MOST_READERS), |(name, path)| {
      let found = std::fs::read(path).map(|bytes| {
         let bytes = crate::seal::open(bytes);
         Found::new(name, &bytes, Some(path.clone()))
      });
      (name.clone(), found)
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_folder_gives_its_plugins_and_nothing_else() {
      let folder = std::env::temp_dir().join(format!("velacord-found-{}", std::process::id()));
      std::fs::create_dir_all(&folder).unwrap();
      let contents = |number: u8| vec![number; usize::from(number) + 1];
      for number in 0..20 {
         std::fs::write(folder.join(format!("p{number:02}.wasm")), contents(number)).unwrap();
      }
      for other in ["readme.md", ".wasm", "wasm"] {
         std::fs::write(folder.join(other), "x").unwrap();
      }
      let mut found = in_folder(&folder);
      found.sort_by(|(left, _), (right, _)| left.cmp(right));
      assert_eq!(found.len(), 20);
      for (number, (name, found)) in (0..).zip(&found) {
         let found = found.as_ref().unwrap();
         assert_eq!(*name, format!("p{number:02}"));
         assert_eq!(found.print, Print::of(&contents(number)));
         assert_eq!(found.size, usize::from(number) + 1);
         assert!(found.manifest.is_err());
      }
      std::fs::remove_dir_all(&folder).unwrap();
      assert!(in_folder(&folder).is_empty());
   }
}
