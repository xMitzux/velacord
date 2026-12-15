use std::path::{
   Path,
   PathBuf,
};

const BUILD_PREFIX: &str = "phoenix-";

pub fn build_version(name: &str) -> Option<Vec<u32>> {
   name
      .strip_prefix(BUILD_PREFIX)?
      .split('.')
      .map(|part| part.parse().ok())
      .collect()
}

pub fn root(build: &Path) -> Option<&Path> {
   build_version(build.file_name()?.to_str()?)?;
   build
      .parent()
      .filter(|root| root.join("Update.exe").is_file())
}

pub fn data_dir(build: &Path) -> Option<PathBuf> {
   let root = root(build)?;
   let moved = moved_data_dir(root);
   Some(moved.filter(|dir| dir.is_dir()).unwrap_or_else(|| root.join("phoenix")))
}

pub fn moved_data_dir(root: &Path) -> Option<PathBuf> {
   let mut name = root.file_name()?.to_owned();
   name.push("-PhoenixData");
   Some(root.with_file_name(name))
}
