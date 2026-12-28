use std::{
   fs,
   io,
   path::{
      Path,
      PathBuf,
   },
};

#[path = "../platform.rs"] mod platform;

fn main() -> io::Result<()> {
   platform::aliases();
   let mut files = Vec::new();
   for root in ["src", "../hook/src"] {
      println!("cargo:rerun-if-changed={root}");
      gather(Path::new(root), &mut files)?;
   }
   files.sort();
   let mut hash = Hash::default();
   for file in files {
      hash.add(file.to_string_lossy().replace('\\', "/").as_bytes());
      let source = fs::read(file)?;
      for line in source.split(|&byte| byte == b'\r') {
         hash.add(line);
      }
   }
   println!("cargo:rustc-env=PHOENIX_SIGS_SOURCE={:016x}", hash.0);
   Ok(())
}

fn gather(folder: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
   for entry in fs::read_dir(folder)? {
      let path = entry?.path();
      if path.is_dir() {
         gather(&path, files)?;
      } else if path.extension().is_some_and(|kind| kind == "rs") {
         files.push(path);
      }
   }
   Ok(())
}

struct Hash(u64);

impl Default for Hash {
   fn default() -> Self {
      Self(0xCBF2_9CE4_8422_2325)
   }
}

impl Hash {
   fn add(&mut self, bytes: &[u8]) {
      const PRIME: u64 = 0x0100_0000_01B3;
      for &byte in bytes {
         self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(PRIME);
      }
   }
}
