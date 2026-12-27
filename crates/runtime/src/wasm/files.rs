use std::{
   fs,
   io::ErrorKind,
   path::{
      Path,
      PathBuf,
   },
};

pub const NAME_LIMIT: usize = 96;
pub const FILE_LIMIT: u64 = 8 * 1024 * 1024;
pub const TOTAL_LIMIT: u64 = 300 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileError {
   BadName,
   TooLarge,
   Full,
   Disk,
}

const RESERVED: [&str; 22] = [
   "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
   "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

#[must_use]
pub fn dir_for(storage: &Path) -> PathBuf {
   let stem = storage
      .file_stem()
      .map(|stem| stem.to_string_lossy().into_owned())
      .unwrap_or_default();
   storage.with_file_name(format!("{stem}.files"))
}

#[must_use]
pub fn valid_name(name: &str) -> bool {
   if name.is_empty() || name.len() > NAME_LIMIT || name.starts_with('.') || name.ends_with('.') {
      return false;
   }
   if !name
      .bytes()
      .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
   {
      return false;
   }
   let stem = name
      .split('.')
      .next()
      .unwrap_or_default()
      .to_ascii_lowercase();
   !RESERVED.contains(&stem.as_str())
}

fn stored(dir: &Path) -> Vec<(String, u64)> {
   let Ok(entries) = fs::read_dir(dir) else {
      return Vec::new();
   };
   entries
      .filter_map(Result::ok)
      .filter_map(|entry| {
         let name = entry.file_name().into_string().ok()?;
         if !valid_name(&name) {
            return None;
         }
         let meta = entry.metadata().ok()?;
         meta.is_file().then(|| (name, meta.len()))
      })
      .collect()
}

pub fn put(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), FileError> {
   put_capped(dir, name, bytes, FILE_LIMIT, TOTAL_LIMIT)
}

fn put_capped(
   dir: &Path,
   name: &str,
   bytes: &[u8],
   file_limit: u64,
   total_limit: u64,
) -> Result<(), FileError> {
   if !valid_name(name) {
      return Err(FileError::BadName);
   }
   let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
   if size > file_limit {
      return Err(FileError::TooLarge);
   }
   let others: u64 = stored(dir)
      .into_iter()
      .filter(|(stored, _)| !stored.eq_ignore_ascii_case(name))
      .map(|(_, len)| len)
      .sum();
   if others.saturating_add(size) > total_limit {
      return Err(FileError::Full);
   }
   crate::atomic_file::replace(&dir.join(name), bytes).map_err(|_| FileError::Disk)
}

#[must_use]
pub fn get(dir: &Path, name: &str) -> Option<Vec<u8>> {
   if !valid_name(name) {
      return None;
   }
   let path = dir.join(name);
   let meta = fs::metadata(&path).ok()?;
   if !meta.is_file() || meta.len() > FILE_LIMIT {
      return None;
   }
   fs::read(path).ok()
}

pub fn remove(dir: &Path, name: &str) -> Result<(), FileError> {
   if !valid_name(name) {
      return Err(FileError::BadName);
   }
   match fs::remove_file(dir.join(name)) {
      Ok(()) => Ok(()),
      Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
      Err(_) => Err(FileError::Disk),
   }
}

#[must_use]
pub fn list(dir: &Path) -> Vec<String> {
   let mut names = stored(dir)
      .into_iter()
      .map(|(name, _)| name)
      .collect::<Vec<_>>();
   names.sort();
   names
}

#[cfg(test)]
mod tests {
   use std::path::PathBuf;

   use super::{
      FILE_LIMIT,
      FileError,
      NAME_LIMIT,
      dir_for,
      get,
      list,
      put,
      put_capped,
      remove,
      valid_name,
   };

   fn scratch(test: &str) -> PathBuf {
      let dir = std::env::temp_dir().join(format!("velacord-files-{test}-{}", std::process::id()));
      let _ = std::fs::remove_dir_all(&dir);
      dir
   }

   #[test]
   fn files_live_next_to_the_plugin_storage() {
      let storage = PathBuf::from("home")
         .join("storage")
         .join("message-vault.json");
      assert_eq!(
         dir_for(&storage),
         PathBuf::from("home")
            .join("storage")
            .join("message-vault.files")
      );
   }

   #[test]
   fn only_plain_names_are_accepted() {
      for good in ["123.webp", "a-b_c.png", "X", "1581248646966415451"] {
         assert!(valid_name(good), "{good}");
      }
      for bad in [
         "",
         ".",
         "..",
         ".hidden",
         "trailing.",
         "../escape",
         "a/b",
         "a\\b",
         "c:x",
         "space name",
         "ümlaut",
         "con",
         "NUL.txt",
         "com1.webp",
         &"a".repeat(NAME_LIMIT + 1),
      ] {
         assert!(!valid_name(bad), "{bad:?}");
      }
      assert!(valid_name(&"a".repeat(NAME_LIMIT)));
   }

   #[test]
   fn a_file_round_trips_and_can_be_removed() {
      let dir = scratch("round");
      assert!(list(&dir).is_empty());
      assert_eq!(get(&dir, "one.webp"), None);
      put(&dir, "one.webp", b"first").unwrap();
      put(&dir, "two.webp", b"second").unwrap();
      put(&dir, "one.webp", b"again").unwrap();
      assert_eq!(get(&dir, "one.webp").as_deref(), Some(&b"again"[..]));
      assert_eq!(list(&dir), ["one.webp", "two.webp"]);
      remove(&dir, "one.webp").unwrap();
      remove(&dir, "one.webp").unwrap();
      assert_eq!(get(&dir, "one.webp"), None);
      assert_eq!(list(&dir), ["two.webp"]);
      let _ = std::fs::remove_dir_all(&dir);
   }

   #[test]
   fn bad_names_never_touch_the_disk() {
      let dir = scratch("names");
      assert_eq!(put(&dir, "../outside", b"x"), Err(FileError::BadName));
      assert_eq!(remove(&dir, "../outside"), Err(FileError::BadName));
      assert_eq!(get(&dir, "../outside"), None);
      assert!(!dir.exists());
   }

   #[test]
   fn leftover_temp_files_are_not_listed() {
      let dir = scratch("temp");
      std::fs::create_dir_all(&dir).unwrap();
      std::fs::write(dir.join(".velacord-1-1.tmp"), b"half").unwrap();
      put(&dir, "kept.webp", b"done").unwrap();
      assert_eq!(list(&dir), ["kept.webp"]);
      let _ = std::fs::remove_dir_all(&dir);
   }

   #[test]
   fn sizes_are_capped() {
      let dir = scratch("caps");
      let big = vec![0u8; usize::try_from(FILE_LIMIT).unwrap() + 1];
      assert_eq!(put(&dir, "big.bin", &big), Err(FileError::TooLarge));
      assert!(list(&dir).is_empty());
      let _ = std::fs::remove_dir_all(&dir);
   }

   #[test]
   fn the_total_per_plugin_is_capped() {
      let dir = scratch("total");
      let chunk = [0u8; 40];
      for index in 0..2 {
         put_capped(&dir, &format!("part-{index}"), &chunk, 50, 100).unwrap();
      }
      assert_eq!(
         put_capped(&dir, "one-more", &chunk, 50, 100),
         Err(FileError::Full)
      );
      assert_eq!(
         put_capped(&dir, "big", &[0u8; 51], 50, 1000),
         Err(FileError::TooLarge)
      );
      put_capped(&dir, "part-0", &chunk, 50, 100).unwrap();
      remove(&dir, "part-0").unwrap();
      put_capped(&dir, "one-more", &chunk, 50, 100).unwrap();
      let _ = std::fs::remove_dir_all(&dir);
   }
}
