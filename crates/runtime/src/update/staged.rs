use std::{
   ffi::OsStr,
   fs::{
      self,
      DirEntry,
   },
   io,
   path::{
      Path,
      PathBuf,
   },
};

use super::{
   Update,
   VERSION,
   install::{
      AT_ONCE,
      added_reach,
      check_installed,
      download,
   },
};
use crate::{
   Error,
   installs,
   io_error,
   parallel,
   whole_file::{
      self,
      if_present,
   },
};

const FOLDER: &str = "plugins.next";
const VERSION_FILE: &str = "loader";

fn emptied_folder() -> Result<PathBuf, String> {
   let state = crate::state().ok_or("the runtime isn't up")?;
   let folder = state.home.join(FOLDER);
   if_present(fs::remove_dir_all(&folder))
      .and_then(|_| fs::create_dir_all(&folder))
      .map_err(|error| format!("{}: {error}", folder.display()))
      .inspect_err(|problem| log::error!("preparing plugins: {problem}"))?;
   Ok(folder)
}

#[must_use]
pub fn lay_plugins_ready(version: &str, update: &Update) -> Vec<String> {
   let folder = match emptied_folder() {
      Ok(folder) => folder,
      Err(problem) => return vec![problem],
   };
   let names = &update.plugins;
   let codes = parallel::map(names, AT_ONCE, |name| download(update, name));
   let failed = names.iter().zip(codes).filter_map(|(name, code)| {
      let staged = code.and_then(|code| stage(&folder, version, name, &code));
      let error = staged.err()?;
      log::error!("couldn't prepare {name}: {error}");
      Some(format!("{name}: {error}"))
   });
   let mut problems = failed.collect::<Vec<_>>();
   if let Err(error) = whole_file::replace(&folder.join(VERSION_FILE), version.as_bytes()) {
      log::error!("preparing plugins: {error}");
      problems.push(format!("marking what waits failed: {error}"));
   }
   problems
}

fn stage(folder: &Path, version: &str, name: &str, code: &[u8]) -> Result<(), String> {
   let _files = installs::file_lock();
   check_installed(name)?;
   let added = added_reach(name, code)?;
   if !added.is_empty() {
      log::info!("{name} doesn't wait for the restart, it wants {added:?} too");
      return Ok(());
   }
   let file = folder.join(format!("{name}.wasm"));
   whole_file::replace(&file, code).map_err(|error| error.to_string())?;
   log::info!("{name} waits for {version}");
   Ok(())
}

pub fn drop_ready(home: &Path, name: &str) -> Result<(), Error> {
   let file = home.join(FOLDER).join(format!("{name}.wasm"));
   if_present(fs::remove_file(&file)).map_err(io_error(&file))?;
   Ok(())
}

pub fn take_ready(home: &Path, plugins: &Path) {
   let folder = home.join(FOLDER);
   let version = if_present(fs::read_to_string(folder.join(VERSION_FILE)));
   let version = version.unwrap_or_else(|error| {
      log::error!("the version of what waits can't be read: {error}");
      None
   });
   let Some(version) = version else {
      return;
   };
   let version = version.trim();
   if version.is_empty() || version > VERSION {
      return;
   }
   match move_in(&folder, plugins) {
      Ok(true) => {},
      Ok(false) => {
         log::warn!("not every plugin for {version} could move in, the next start tries again");
         return;
      },
      Err(error) => {
         log::error!("the prepared plugins: {error}");
         return;
      },
   }
   match fs::remove_dir_all(&folder) {
      Ok(()) => log::info!("the plugins for {version} moved in"),
      Err(error) => log::error!("clearing what waited failed: {error}"),
   }
}

fn move_in(folder: &Path, plugins: &Path) -> io::Result<bool> {
   fs::create_dir_all(plugins)?;
   let mut moved_all = true;
   for entry in fs::read_dir(folder)? {
      if let Err(error) = entry.and_then(|entry| move_one(&entry, plugins)) {
         log::error!("a prepared plugin: {error}");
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
         return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
         ));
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
         if_present(fs::remove_dir_all(&home)).unwrap();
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
         take_ready(&self.0, &self.0.join("plugins"));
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
      drop_ready(&home.0, "edited").unwrap();
      drop_ready(&home.0, "edited").unwrap();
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
