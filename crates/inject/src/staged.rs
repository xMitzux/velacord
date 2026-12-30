use std::{
   fs,
   io,
   path::{
      Path,
      PathBuf,
   },
};

use crate::{
   channel,
   discord,
   trouble::{
      Explain as _,
      Result,
   },
   version_info,
};

const BY_HAND: &str = "manual";
const BY_HAND_NAME: &str = "manual.label";

pub fn apply(waiting: &Path, app: &Path) -> Result<PathBuf> {
   if let Some(root) = channel::root(app) {
      return add_build(waiting, root, app);
   }
   let by_hand = waiting.join(BY_HAND);
   if by_hand.is_dir() {
      put_in(&by_hand, app)?;
      forget(&waiting.join(BY_HAND_NAME));
   } else if let Some((version, staged)) = newest(waiting) {
      let wanted = match discord::client(app) {
         Some(client) => version_info::of(&client).is_some_and(|installed| installed < version),
         None => true,
      };
      if wanted {
         put_in(&staged, app)?;
      }
      forget(&staged);
   }
   Ok(app.to_owned())
}

pub fn version_to_start(waiting: &Path, app: &Path) -> Option<String> {
   let installed = discord::version(app);
   let version = if channel::root(app).is_some() {
      installed
   } else if waiting.join(BY_HAND).is_dir() {
      None
   } else {
      installed.max(newest(waiting).map(|(version, _)| version))
   };
   version.map(|version| version_info::display(&version))
}

fn newest(waiting: &Path) -> Option<(Vec<u32>, PathBuf)> {
   fs::read_dir(waiting)
      .ok()?
      .filter_map(|entry| {
         let folder = entry.ok()?.path();
         let name = folder.file_name()?.to_str()?;
         let version = name
            .split('.')
            .map(|part| part.parse().ok())
            .collect::<Option<Vec<u32>>>()?;
         folder.is_dir().then_some((version, folder))
      })
      .max()
}

fn add_build(waiting: &Path, root: &Path, app: &Path) -> Result<PathBuf> {
   let Some((version, staged)) = newest(waiting) else {
      return Ok(app.to_owned());
   };
   let name = version_info::display(&version);
   let build = root.join(format!("phoenix-{name}"));
   if discord::version(app) < Some(version) && !build.exists() {
      move_folder(&staged, &build)
         .explain(|| format!("Velacord couldn't add Discord {name} next to your Discord"))?;
   } else {
      forget(&staged);
   }
   Ok(discord::discord_inside(root).unwrap_or_else(|| app.to_owned()))
}

fn put_in(staged: &Path, app: &Path) -> Result<()> {
   let before = discord::client(app);
   swap(staged, app)?;
   let now = discord::client(app);
   if let Some(before) = before
      && now.is_some_and(|now| now != before)
   {
      forget(&before);
   }
   forget(staged);
   Ok(())
}

fn forget(path: &Path) {
   let gone = if path.is_dir() {
      fs::remove_dir_all(path)
   } else {
      fs::remove_file(path)
   };
   if let Err(err) = gone
      && err.kind() != io::ErrorKind::NotFound
   {
      eprintln!("{}: {err}", path.display());
   }
}

struct Swapped {
   from:   PathBuf,
   to:     PathBuf,
   before: Option<PathBuf>,
}

impl Swapped {
   fn new(from: PathBuf, to: PathBuf) -> io::Result<Self> {
      if let Some(folder) = to.parent() {
         fs::create_dir_all(folder)?;
      }
      let before = to.is_file().then(|| with_ending(&to, ".velacord-old"));
      if let Some(before) = &before {
         forget(before);
         fs::rename(&to, before)?;
      }
      let moved = move_file(&from, &to);
      if moved.is_err()
         && let Some(before) = &before
      {
         fs::rename(before, &to)?;
      }
      moved.map(|()| Self { from, to, before })
   }

   fn undo(&self) -> io::Result<()> {
      move_file(&self.to, &self.from)?;
      self
         .before
         .as_ref()
         .map_or(Ok(()), |before| fs::rename(before, &self.to))
   }
}

fn swap(staged: &Path, app: &Path) -> Result<()> {
   let mut done = Vec::new();
   let result = files(staged)?.into_iter().try_for_each(|file| {
      done.push(Swapped::new(staged.join(&file), app.join(&file))?);
      Ok::<_, io::Error>(())
   });
   let Err(err) = result else {
      done
         .iter()
         .filter_map(|file| file.before.as_deref())
         .for_each(forget);
      return Ok(());
   };
   let stuck = done
      .iter()
      .rev()
      .filter(|file| file.undo().is_err())
      .map(|file| file.to.display().to_string())
      .collect::<Vec<_>>();
   if stuck.is_empty() {
      return Err(format!("The new Discord couldn't be put in place: {err}").into());
   }
   Err(
      format!(
         "The new Discord couldn't be put in place ({err}), and these files couldn't be put back \
          either: {}. Please install Discord again.",
         stuck.join(", ")
      )
      .into(),
   )
}

fn files(folder: &Path) -> io::Result<Vec<PathBuf>> {
   let mut found = Vec::new();
   let mut open = vec![PathBuf::new()];
   while let Some(inner) = open.pop() {
      for entry in fs::read_dir(folder.join(&inner))? {
         let entry = entry?;
         let path = inner.join(entry.file_name());
         if entry.file_type()?.is_dir() {
            open.push(path);
         } else {
            found.push(path);
         }
      }
   }
   Ok(found)
}

fn move_file(from: &Path, to: &Path) -> io::Result<()> {
   on_one_drive(fs::rename(from, to)).unwrap_or_else(|| {
      copy_file(from, to)?;
      fs::remove_file(from)
   })
}

fn move_folder(from: &Path, to: &Path) -> io::Result<()> {
   on_one_drive(fs::rename(from, to)).unwrap_or_else(|| {
      copy_folder(from, to)?;
      forget(from);
      Ok(())
   })
}

fn on_one_drive(moved: io::Result<()>) -> Option<io::Result<()>> {
   Some(moved)
      .filter(|moved| !matches!(moved, Err(err) if err.kind() == io::ErrorKind::CrossesDevices))
}

fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
   through_a_fresh_copy(to, |fresh| fs::copy(from, fresh).map(drop))
}

fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
   through_a_fresh_copy(to, |fresh| {
      for file in files(from)? {
         let to = fresh.join(&file);
         if let Some(folder) = to.parent() {
            fs::create_dir_all(folder)?;
         }
         fs::copy(from.join(file), to)?;
      }
      Ok(())
   })
}

fn through_a_fresh_copy(to: &Path, copy: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
   let fresh = with_ending(to, ".velacord-new");
   forget(&fresh);
   let copied = copy(&fresh).and_then(|()| fs::rename(&fresh, to));
   if copied.is_err() {
      forget(&fresh);
   }
   copied
}

fn with_ending(path: &Path, ending: &str) -> PathBuf {
   let mut name = path.as_os_str().to_owned();
   name.push(ending);
   name.into()
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::scratch::Folder;

   #[test]
   fn a_newer_discord_replaces_the_files_and_the_old_program() {
      let root = Folder::new();
      let (waiting, app) = (root.at("waiting"), root.at("app"));
      root.put(r"waiting\100.0.0\x", "older");
      root.put_program(r"waiting\100.0.1\DiscordDevelopment.exe");
      root.put(r"waiting\100.0.1\modules\deep\a.dll", "added");
      root.put(r"waiting\100.0.1\b.dll", "new");
      root.put(r"waiting\note\x", "");
      root.put(r"app\b.dll", "old");
      root.put(r"app\mine.txt", "mine");
      root.put_program(r"app\Discord.exe");
      assert_eq!(version_to_start(&waiting, &app).as_deref(), Some("100.0.1"));
      assert_eq!(apply(&waiting, &app).unwrap(), app);
      assert_eq!(root.names("app"), [
         "DiscordDevelopment.exe",
         "b.dll",
         "mine.txt",
         "modules"
      ]);
      assert_eq!(root.read(r"app\modules\deep\a.dll"), "added");
      assert_eq!(root.read(r"app\b.dll"), "new");
      assert_eq!(root.read(r"app\mine.txt"), "mine");
      assert_eq!(root.names("waiting"), ["100.0.0", "note"]);
   }

   #[test]
   fn an_older_or_unknown_discord_is_not_put_in() {
      let root = Folder::new();
      let (waiting, app) = (root.at("waiting"), root.at("app"));
      root.put(r"waiting\0.1.0.1\Discord.exe", "older");
      root.put_program(r"app\Discord.exe");
      let installed = fs::read(root.at(r"app\Discord.exe")).unwrap();
      let version = version_to_start(&waiting, &app).unwrap();
      assert_ne!(version, "0.1.0.1");
      apply(&waiting, &app).unwrap();
      assert_eq!(fs::read(root.at(r"app\Discord.exe")).unwrap(), installed);
      assert!(root.names("waiting").is_empty());

      root.put(r"app\Discord.exe", "no version");
      root.put(r"waiting\100.0\Discord.exe", "new");
      apply(&waiting, &app).unwrap();
      assert_eq!(root.read(r"app\Discord.exe"), "no version");
      assert!(root.names("waiting").is_empty());

      fs::remove_file(root.at(r"app\Discord.exe")).unwrap();
      root.put(r"waiting\0.1\Discord.exe", "first");
      assert_eq!(version_to_start(&waiting, &app).as_deref(), Some("0.1"));
      apply(&waiting, &app).unwrap();
      assert_eq!(root.read(r"app\Discord.exe"), "first");
      assert_eq!(version_to_start(&waiting, &app), None);
      assert_eq!(apply(&root.at("missing"), &app).unwrap(), app);
   }

   #[test]
   fn a_discord_picked_by_hand_may_be_older() {
      let root = Folder::new();
      let (waiting, app) = (root.at("waiting"), root.at("app"));
      root.put(r"waiting\manual\DiscordCanary.exe", "picked");
      root.put(
         r"waiting\manual\discord-packaging.json",
         r#"{"runtime_executable": "DiscordCanary.exe"}"#,
      );
      root.put(r"waiting\manual.label", "canary");
      root.put(r"waiting\100.0\Discord.exe", "newer");
      root.put_program(r"app\Discord.exe");
      assert_eq!(version_to_start(&waiting, &app), None);
      apply(&waiting, &app).unwrap();
      assert_eq!(root.names("app"), [
         "DiscordCanary.exe",
         "discord-packaging.json"
      ]);
      assert_eq!(root.names("waiting"), ["100.0"]);
   }

   #[test]
   fn a_channel_install_gets_a_second_build() {
      let root = Folder::new();
      let (waiting, app) = (root.at("waiting"), root.at(r"Discord\phoenix-2.0.1"));
      root.put(r"Discord\Update.exe", "");
      root.put_program(r"Discord\phoenix-2.0.1\Discord.exe");
      root.put(r"Discord\phoenix-2.0.1\discord_media.exe", "");
      assert_eq!(apply(&waiting, &app).unwrap(), app);
      root.put(r"waiting\0.0.1\Discord.exe", "older");
      assert_eq!(apply(&waiting, &app).unwrap(), app);
      assert_eq!(root.names("Discord"), ["Update.exe", "phoenix-2.0.1"]);

      root.put_program(r"waiting\100.0\Discord.exe");
      root.put(r"waiting\100.0\discord_media.exe", "");
      assert_ne!(version_to_start(&waiting, &app).as_deref(), Some("100.0"));
      assert_eq!(
         apply(&waiting, &app).unwrap(),
         root.at(r"Discord\phoenix-100.0")
      );
      assert_eq!(root.names("Discord"), [
         "Update.exe",
         "phoenix-100.0",
         "phoenix-2.0.1"
      ]);
      assert!(root.names("waiting").is_empty());
   }

   #[test]
   fn a_file_in_use_puts_everything_back() {
      use std::os::windows::fs::OpenOptionsExt as _;

      let root = Folder::new();
      let (waiting, app) = (root.at("waiting"), root.at("app"));
      for name in ["a.dll", "m.dll", "z.dll"] {
         root.put(&format!(r"waiting\1.0\{name}"), "new");
         root.put(&format!(r"app\{name}"), "old");
      }
      let used = fs::OpenOptions::new()
         .read(true)
         .share_mode(1)
         .open(root.at(r"app\m.dll"))
         .unwrap();
      let told = apply(&waiting, &app).unwrap_err().for_people();
      assert!(
         told.starts_with("The new Discord couldn't be put in place: "),
         "{told}"
      );
      drop(used);
      assert_eq!(root.names("app"), ["a.dll", "m.dll", "z.dll"]);
      assert_eq!(root.names(r"waiting\1.0"), ["a.dll", "m.dll", "z.dll"]);
      for name in ["a.dll", "m.dll", "z.dll"] {
         assert_eq!(root.read(&format!(r"app\{name}")), "old");
      }
      apply(&waiting, &app).unwrap();
      assert_eq!(root.names("app"), ["a.dll", "m.dll", "z.dll"]);
      assert_eq!(root.read(r"app\m.dll"), "new");
   }

   #[test]
   fn copies_to_another_drive_whole_or_not_at_all() {
      let root = Folder::new();
      root.put(r"from\Discord.exe", "new");
      root.put(r"from\modules\a.dll", "added");
      copy_folder(&root.at("from"), &root.at("to")).unwrap();
      assert_eq!(root.names("to"), ["Discord.exe", "modules"]);
      assert_eq!(root.read(r"to\modules\a.dll"), "added");
      root.put(r"from\Discord.exe", "newer");
      copy_file(&root.at(r"from\Discord.exe"), &root.at(r"to\Discord.exe")).unwrap();
      assert_eq!(root.read(r"to\Discord.exe"), "newer");
      assert!(copy_file(&root.at("missing"), &root.at(r"to\Discord.exe")).is_err());
      assert_eq!(root.read(r"to\Discord.exe"), "newer");
      assert!(copy_folder(&root.at("missing"), &root.at("other")).is_err());
      assert_eq!(root.names("."), ["from", "to"]);
   }
}
