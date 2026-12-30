use std::{
   fs::{
      self,
      File,
   },
   io::{
      self,
      ErrorKind,
      Write as _,
   },
   path::{
      Path,
      PathBuf,
   },
   process,
   sync::atomic::{
      AtomicU64,
      Ordering,
   },
};

use serde::de::DeserializeOwned;

pub(crate) fn if_present<T>(done: io::Result<T>) -> io::Result<Option<T>> {
   match done {
      Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
      done => done.map(Some),
   }
}

pub(crate) fn load_json<T: Default + DeserializeOwned>(
   path: &Path,
) -> io::Result<serde_json::Result<T>> {
   let saved = if_present(fs::read(path))?;
   Ok(saved.map_or_else(|| Ok(T::default()), |saved| serde_json::from_slice(&saved)))
}

fn draft_beside(path: &Path) -> io::Result<(PathBuf, File)> {
   static DRAFTS: AtomicU64 = AtomicU64::new(0);

   let mut options = File::options();
   options.write(true).create_new(true);
   #[cfg(unix)]
   std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
   loop {
      let number = DRAFTS.fetch_add(1, Ordering::Relaxed);
      let draft = path.with_file_name(format!(".velacord-{}-{number}.tmp", process::id()));
      match options.open(&draft) {
         Err(error) if error.kind() == ErrorKind::AlreadyExists => {},
         opened => return opened.map(|file| (draft, file)),
      }
   }
}

pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
   path.parent().map_or(Ok(()), fs::create_dir_all)?;
   let (draft, mut file) = draft_beside(path)?;
   let written = file.write_all(bytes).and_then(|()| file.sync_all());
   drop(file);
   let replaced = written.and_then(|()| fs::rename(&draft, path));
   if replaced.is_err()
      && let Err(error) = fs::remove_file(&draft)
   {
      log::warn!("{}: {error}", draft.display());
   }
   replaced
}

pub fn write_only_changes(path: &Path, bytes: &[u8]) -> io::Result<()> {
   match if_present(fs::read(path))? {
      Some(saved) if saved == bytes => Ok(()),
      _ => replace(path, bytes),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_missing_file_is_the_default_and_a_broken_one_is_told() {
      let folder = std::env::temp_dir().join(format!("velacord-json-{}", process::id()));
      let file = folder.join("numbers.json");
      let numbers = || load_json::<Vec<u8>>(&file).unwrap();
      assert!(numbers().unwrap().is_empty());
      replace(&file, b"[4, 2]").unwrap();
      assert_eq!(numbers().unwrap(), [4, 2]);
      replace(&file, b"[4,").unwrap();
      assert!(numbers().is_err());
      assert!(load_json::<Vec<u8>>(&folder).is_err());
      assert!(if_present(fs::remove_file(&file)).unwrap().is_some());
      assert!(if_present(fs::remove_file(&file)).unwrap().is_none());
      fs::remove_dir_all(folder).unwrap();
   }

   #[test]
   fn a_file_is_replaced_whole_and_leaves_nothing_behind() {
      let folder = std::env::temp_dir().join(format!("velacord-replace-{}", process::id()));
      let file = folder.join("deep").join("settings.json");
      for bytes in [b"one".as_slice(), b"two", b"two", b""] {
         write_only_changes(&file, bytes).unwrap();
         assert_eq!(fs::read(&file).unwrap(), bytes);
      }
      let changed = fs::metadata(&file).unwrap().modified().unwrap();
      write_only_changes(&file, b"").unwrap();
      assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), changed);
      fs::create_dir(folder.join("taken")).unwrap();
      fs::write(folder.join("taken").join("x"), "x").unwrap();
      assert!(replace(&folder.join("taken"), b"x").is_err());
      assert!(write_only_changes(&folder.join("taken"), b"x").is_err());
      assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
      assert_eq!(fs::read_dir(folder.join("deep")).unwrap().count(), 1);
      fs::remove_dir_all(folder).unwrap();
   }
}
