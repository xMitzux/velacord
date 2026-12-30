use std::path::{
   Path,
   PathBuf,
};

use serde::{
   Serialize,
   de::DeserializeOwned,
};

use crate::{
   Error,
   io_error,
   whole_file,
};

pub fn in_home(name: &str) -> Option<PathBuf> {
   crate::state().map(|state| state.home.join(name))
}

pub fn read<T: DeserializeOwned + Default>(file: &Path) -> T {
   let saved = whole_file::load_json(file).and_then(|saved| Ok(saved?));
   saved.unwrap_or_else(|error| {
      log::warn!("{}: {error}", file.display());
      T::default()
   })
}

pub fn write(file: &Path, value: &impl Serialize) -> Result<(), Error> {
   let written = serde_json::to_vec_pretty(value)
      .map_err(Into::into)
      .and_then(|json| whole_file::write_only_changes(file, &json));
   written.map_err(io_error(file))
}

#[cfg(test)]
pub mod tests {
   use std::fs;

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
