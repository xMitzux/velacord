use std::{
   fs,
   io::ErrorKind,
   path::{
      Path,
      PathBuf,
   },
};

use serde::{
   Serialize,
   de::DeserializeOwned,
};

use super::RepoError;
use crate::atomic_file;

pub fn in_home(name: &str) -> Option<PathBuf> {
   crate::state().map(|state| state.home.join(name))
}

pub fn read<T: DeserializeOwned + Default>(file: &Path) -> T {
   let problem = match fs::read(file) {
      Ok(saved) => {
         match serde_json::from_slice(&saved) {
            Ok(value) => return value,
            Err(error) => error.to_string(),
         }
      },
      Err(error) if error.kind() == ErrorKind::NotFound => return T::default(),
      Err(error) => error.to_string(),
   };
   log::warn!("{}: {problem}", file.display());
   T::default()
}

pub fn write(file: &Path, value: &impl Serialize) -> Result<(), RepoError> {
   let written = serde_json::to_vec_pretty(value)
      .map_err(Into::into)
      .and_then(|json| atomic_file::write_if_changed(file, &json));
   written.map_err(|source| {
      RepoError::Io {
         path: file.to_owned(),
         source,
      }
   })
}

#[cfg(test)]
pub mod tests {
   use super::*;

   pub fn folder(name: &str) -> PathBuf {
      let own = format!("velacord-repos-{name}-{}", std::process::id());
      let folder = std::env::temp_dir().join(own);
      fs::create_dir_all(&folder).unwrap();
      folder
   }

   #[test]
   fn a_missing_or_broken_file_counts_as_empty() {
      let folder = folder("disk");
      let file = folder.join("list.json");
      assert!(read::<Vec<String>>(&file).is_empty());
      write(&file, &["a", "b"]).unwrap();
      assert_eq!(read::<Vec<String>>(&file), ["a", "b"]);
      fs::write(&file, "nothing").unwrap();
      assert!(read::<Vec<String>>(&file).is_empty());
      let error = write(&folder, &[1]).unwrap_err().to_string();
      assert!(error.starts_with(&folder.display().to_string()), "{error}");
      fs::remove_dir_all(folder).unwrap();
   }
}
