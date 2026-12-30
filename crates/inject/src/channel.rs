use std::path::{
   Path,
   PathBuf,
};

pub fn build_version(folder: &str) -> Option<Vec<u32>> {
   let numbers = folder.strip_prefix("phoenix-")?.split('.');
   numbers.map(|number| number.parse().ok()).collect()
}

pub fn root(build: &Path) -> Option<&Path> {
   let named = build
      .file_name()
      .and_then(|folder| build_version(folder.to_str()?));
   let root = build.parent()?;
   (named.is_some() && root.join("Update.exe").is_file()).then_some(root)
}

pub fn moved_data_dir(root: &Path) -> Option<PathBuf> {
   let mut folder = root.file_name()?.to_os_string();
   folder.push("-PhoenixData");
   Some(root.with_file_name(folder))
}

pub fn folder_for_data(build: &Path) -> Option<PathBuf> {
   let root = root(build)?;
   match moved_data_dir(root) {
      Some(moved) if moved.is_dir() => Some(moved),
      _ => Some(root.join("phoenix")),
   }
}
