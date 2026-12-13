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
   root(build).map(|root| root.join("phoenix"))
}
