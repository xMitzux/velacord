use std::{
   ffi::OsStr,
   fs::{
      self,
      DirEntry,
   },
   io::{
      self,
      ErrorKind,
   },
   path::Path,
};

use super::{
   Update,
   VERSION,
   install::{
      added_reach,
      check_installed,
      download,
   },
};
use crate::{
   Error,
   atomic_file,
   installs,
   io_error,
   parallel,
};

const FOLDER: &str = "plugins.next";
const VERSION_FILE: &str = "loader";
const AT_ONCE: usize = 8;

fn or_missing(done: io::Result<()>) -> io::Result<()> {
   match done {
      Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
      done => done,
   }
}

#[must_use]
pub fn stage_plugins(version: &str, update: &Update) -> Vec<String> {
   let Some(state) = crate::state() else {
      return vec!["runtime not started".to_owned()];
   };
   let folder = state.home.join(FOLDER);
   let emptied = or_missing(fs::remove_dir_all(&folder)).and_then(|()| fs::create_dir_all(&folder));
   if let Err(error) = emptied {
      let problem = format!("{}: {error}", folder.display());
      log::error!("staging plugins: {problem}");
      return vec![problem];
   }
   let names = &update.plugins;
   let codes = parallel::map(names, AT_ONCE, |name| download(update, name));
   let mut problems = Vec::new();
   for (name, code) in names.iter().zip(codes) {
      match code.and_then(|code| stage(&folder, name, &code)) {
         Ok(true) => log::info!("staged plugin {name} for {version}"),
         Ok(false) => {},
         Err(error) => {
            log::error!("staging {name} failed: {error}");
            problems.push(format!("{name}: {error}"));
         },
      }
   }
   if let Err(error) = atomic_file::replace(&folder.join(VERSION_FILE), version.as_bytes()) {
      log::error!("staging plugins: {error}");
      problems.push(format!("write stage marker: {error}"));
   }
   problems
}

fn stage(folder: &Path, name: &str, code: &[u8]) -> Result<bool, String> {
   let _files = installs::file_lock();
   check_installed(name)?;
   let added = added_reach(name, code)?;
   if !added.is_empty() {
      log::info!("not staging {name}, it asks for {added:?}");
      return Ok(false);
   }
   let file = folder.join(format!("{name}.wasm"));
   atomic_file::replace(&file, code).map_err(|error| error.to_string())?;
   Ok(true)
}

pub fn discard_staged(home: &Path, name: &str) -> Result<(), Error> {
   let file = home.join(FOLDER).join(format!("{name}.wasm"));
   or_missing(fs::remove_file(&file)).map_err(io_error(&file))
}

pub fn adopt_staged(home: &Path, plugins: &Path) {
   let folder = home.join(FOLDER);
   let version = match fs::read_to_string(folder.join(VERSION_FILE)) {
      Ok(version) => version,
      Err(error) => {
         if error.kind() != ErrorKind::NotFound {
            log::error!("reading staged plugin version: {error}");
         }
         return;
      },
   };
   let version = version.trim();
   if version.is_empty() || version > VERSION {
      return;
   }
   match move_in(&folder, plugins) {
      Ok(true) => {},
      Ok(false) => {
         log::warn!("some plugins staged for {version} could not be moved, keeping them for retry");
         return;
      },
      Err(error) => {
         log::error!("staged plugins: {error}");
         return;
      },
   }
   match fs::remove_dir_all(&folder) {
      Ok(()) => log::info!("moved in the plugins staged for {version}"),
      Err(error) => log::error!("cleaning up staged plugins: {error}"),
   }
}

fn move_in(folder: &Path, plugins: &Path) -> io::Result<bool> {
   fs::create_dir_all(plugins)?;
   let mut moved_all = true;
   for entry in fs::read_dir(folder)? {
      if let Err(error) = entry.and_then(|entry| move_one(&entry, plugins)) {
         log::error!("staged plugin: {error}");
         moved_all = false;
      }
   }
   Ok(moved_all)
}

fn move_one(entry: &DirEntry, plugins: &Path) -> io::Result<()> {
   let from = entry.path();
   if from.extension() != Some(OsStr::new("wasm")) {
      return Ok(());
   }
   let to = plugins.join(entry.file_name());
   let moved = entry.file_type().and_then(|kind| {
      if !kind.is_file() {
         return Err(io::Error::new(ErrorKind::InvalidData, "not a regular file"));
      }
      fs::rename(&from, &to)
   });
   moved.map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", from.display())))
}

#[cfg(test)]
mod tests {
   use std::{
      env,
      path::PathBuf,
      process,
   };

   use super::*;

   struct Home(PathBuf);

   impl Home {
      fn new(name: &str) -> Self {
         let home = env::temp_dir().join(format!("velacord-staged-{}-{name}", process::id()));
         or_missing(fs::remove_dir_all(&home)).unwrap();
         fs::create_dir_all(home.join(FOLDER)).unwrap();
         Self(home)
      }

      fn stage(&self, file: &str, text: &str) {
         fs::write(self.0.join(FOLDER).join(file), text).unwrap();
      }

      fn plugin(&self, file: &str) -> PathBuf {
         self.0.join("plugins").join(file)
      }

      fn adopt(&self) {
         adopt_staged(&self.0, &self.0.join("plugins"));
      }

      fn waits(&self) -> bool {
         self.0.join(FOLDER).exists()
      }
   }

   impl Drop for Home {
      fn drop(&mut self) {
         fs::remove_dir_all(&self.0).unwrap();
      }
   }

   #[test]
   fn a_plugin_that_cannot_be_moved_is_kept_and_tried_again() {
      let home = Home::new("retry");
      fs::create_dir_all(home.plugin("blocked.wasm")).unwrap();
      for file in ["good.wasm", "blocked.wasm", "partial.pending"] {
         home.stage(file, file);
      }
      home.stage(VERSION_FILE, VERSION);
      home.adopt();
      assert_eq!(fs::read(home.plugin("good.wasm")).unwrap(), b"good.wasm");
      assert!(home.waits() && !home.plugin("partial.pending").exists());
      fs::remove_dir(home.plugin("blocked.wasm")).unwrap();
      home.adopt();
      assert_eq!(
         fs::read(home.plugin("blocked.wasm")).unwrap(),
         b"blocked.wasm"
      );
      assert!(!home.waits());
   }

   #[test]
   fn a_change_by_hand_wins_over_the_staged_update() {
      let home = Home::new("by-hand");
      home.stage("edited.wasm", "older");
      home.stage("other.wasm", "update");
      home.stage(VERSION_FILE, VERSION);
      discard_staged(&home.0, "edited").unwrap();
      discard_staged(&home.0, "edited").unwrap();
      home.adopt();
      assert!(!home.plugin("edited.wasm").exists() && home.plugin("other.wasm").exists());
   }

   #[test]
   fn plugins_wait_for_their_own_version() {
      let home = Home::new("version");
      home.stage("good.wasm", "good");
      home.adopt();
      for version in ["", " \n", &format!("{VERSION}z")] {
         home.stage(VERSION_FILE, version);
         home.adopt();
      }
      assert!(home.waits() && !home.0.join("plugins").exists());
   }
}
