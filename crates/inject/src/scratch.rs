use std::{
   env,
   fs,
   path::{
      Path,
      PathBuf,
   },
   process,
   sync::atomic::{
      AtomicU32,
      Ordering::Relaxed,
   },
};

pub struct Folder(PathBuf);

impl Folder {
   pub fn new() -> Self {
      static MADE: AtomicU32 = AtomicU32::new(0);
      let number = MADE.fetch_add(1, Relaxed);
      let folder = env::temp_dir().join(format!("velacord-test-{}-{number}", process::id()));
      fs::create_dir_all(&folder).unwrap();
      Self(folder)
   }

   pub fn at(&self, path: &str) -> PathBuf {
      self.0.join(path)
   }

   pub fn path(&self) -> &Path {
      &self.0
   }

   pub fn put(&self, path: &str, text: impl AsRef<[u8]>) -> PathBuf {
      let file = self.at(path);
      fs::create_dir_all(file.parent().unwrap()).unwrap();
      fs::write(&file, text).unwrap();
      file
   }

   pub fn put_program(&self, path: &str) -> PathBuf {
      let system = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32");
      self.put(path, fs::read(system.join("kernel32.dll")).unwrap())
   }

   pub fn read(&self, path: &str) -> String {
      fs::read_to_string(self.at(path)).unwrap()
   }

   pub fn names(&self, path: &str) -> Vec<String> {
      let mut names = fs::read_dir(self.at(path))
         .unwrap()
         .map(|entry| entry.unwrap().file_name().into_string().unwrap())
         .collect::<Vec<_>>();
      names.sort_unstable();
      names
   }
}

impl Drop for Folder {
   fn drop(&mut self) {
      let _ = fs::remove_dir_all(&self.0);
   }
}
