use std::{
   fs,
   io,
   path::{
      Path,
      PathBuf,
   },
   time::{
      Duration,
      SystemTime,
   },
};

pub const FOLDER: &str = "VelacordData";
const PARTIAL: &str = "VelacordData.partial-";
const OLD_NAME: &str = "velacord";
const LAUNCHER: &str = "Velacord";
const CHOICES: &str = "plugins.json";
const CONF: &str = "launcher.conf";
const STREAK: &str = "unclean-starts";
const MOVED_FROM: &str = "moved-from.txt";
const CACHE: &str = "cache";
const DEV: &str = "dev";
const LEFT_OUT: [&str; 6] = [
   "last-crash.txt",
   STREAK,
   "took-old-folder",
   "velacord.log",
   DEV,
   MOVED_FROM,
];
const STALE_PARTIAL: Duration = Duration::from_secs(600);

#[derive(Debug, PartialEq, Eq)]
pub struct Settled {
   pub home:  PathBuf,
   pub moved: Vec<PathBuf>,
}

pub fn settle(local: &Path, current: &Path) -> Result<Settled, String> {
   let home = local.join(FOLDER);
   if home.is_dir() {
      return Ok(Settled {
         home,
         moved: Vec::new(),
      });
   }
   drop_stale_partials(local);
   let found = old_homes(local, current);
   if found.is_empty() {
      fs::create_dir_all(&home).map_err(|err| format!("create {}: {err}", home.display()))?;
      return Ok(Settled {
         home,
         moved: Vec::new(),
      });
   }
   let partial = local.join(format!("{PARTIAL}{}", std::process::id()));
   let _ = fs::remove_dir_all(&partial);
   if let Err(err) = build(&found, &partial) {
      let _ = fs::remove_dir_all(&partial);
      return Err(err);
   }
   if let Err(err) = fs::rename(&partial, &home) {
      let _ = fs::remove_dir_all(&partial);
      if home.is_dir() {
         return Ok(Settled {
            home,
            moved: Vec::new(),
         });
      }
      return Err(format!(
         "rename {} to {}: {err}",
         partial.display(),
         home.display()
      ));
   }
   Ok(Settled { home, moved: found })
}

pub fn clean_up(home: &Path) -> Vec<String> {
   let list = home.join(MOVED_FROM);
   let Ok(text) = fs::read_to_string(&list) else {
      return Vec::new();
   };
   let Some(moved_at) = modified(&list) else {
      return Vec::new();
   };
   let mut kept = Vec::new();
   let mut said = Vec::new();
   for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
      let old = PathBuf::from(line);
      if !old.is_dir() || !is_old_home(&old) {
         continue;
      }
      if home.parent().is_none_or(|local| protected(local, &old)) || same_dir(&old, home) {
         continue;
      }
      if last_used(&old).is_some_and(|used| used > moved_at) {
         said.push(format!(
            "kept {}, it was used after the move",
            old.display()
         ));
         kept.push(line.to_owned());
         continue;
      }
      match fs::remove_dir_all(&old) {
         Ok(()) => said.push(format!("removed the old folder {}", old.display())),
         Err(err) => {
            said.push(format!("couldn't remove {}: {err}", old.display()));
            kept.push(line.to_owned());
         },
      }
   }
   let _ = if kept.is_empty() {
      fs::remove_file(&list)
   } else {
      fs::write(&list, kept.join("\n") + "\n")
   };
   said
}

fn drop_stale_partials(local: &Path) {
   let Ok(entries) = fs::read_dir(local) else {
      return;
   };
   for entry in entries.flatten() {
      let stale = entry
         .file_name()
         .to_str()
         .is_some_and(|name| name.starts_with(PARTIAL))
         && entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > STALE_PARTIAL));
      if stale {
         let _ = fs::remove_dir_all(entry.path());
      }
   }
}

fn old_homes(local: &Path, current: &Path) -> Vec<PathBuf> {
   let mut candidates = vec![current.to_owned()];
   if let Ok(entries) = fs::read_dir(local) {
      for entry in entries.flatten() {
         if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
         }
         let dir = entry.path();
         candidates.push(dir.join("phoenix").join(OLD_NAME));
         candidates.push(dir.join(OLD_NAME));
      }
   }
   let mut found: Vec<PathBuf> = Vec::new();
   for dir in candidates {
      if is_old_home(&dir)
         && !protected(local, &dir)
         && !found.iter().any(|known| same_dir(known, &dir))
      {
         found.push(dir);
      }
   }
   found.sort_by_key(|dir| std::cmp::Reverse(last_used(dir)));
   found
}

fn protected(local: &Path, dir: &Path) -> bool {
   fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_symlink())
      || same_dir(dir, local)
      || same_dir(dir, &local.join(LAUNCHER))
      || same_dir(dir, &local.join(FOLDER))
}

fn is_old_home(dir: &Path) -> bool {
   dir.file_name()
      .is_some_and(|name| name.eq_ignore_ascii_case(OLD_NAME))
      && !dir.join(DEV).exists()
      && (dir.join(CHOICES).is_file()
         || dir.join(CONF).is_file()
         || plugin_files(dir).next().is_some())
}

fn same_dir(left: &Path, right: &Path) -> bool {
   match (left.canonicalize(), right.canonicalize()) {
      (Ok(left), Ok(right)) => left == right,
      _ => left.as_os_str().eq_ignore_ascii_case(right.as_os_str()),
   }
}

fn modified(path: &Path) -> Option<SystemTime> {
   fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

fn last_used(dir: &Path) -> Option<SystemTime> {
   [CHOICES, CONF, STREAK]
      .iter()
      .filter_map(|name| modified(&dir.join(name)))
      .max()
}

fn plugin_files(dir: &Path) -> impl Iterator<Item = std::ffi::OsString> {
   fs::read_dir(dir.join("plugins"))
      .into_iter()
      .flatten()
      .flatten()
      .filter(|entry| {
         entry
            .path()
            .extension()
            .is_some_and(|ext| ext == "wasm" || ext == "js")
      })
      .map(|entry| entry.file_name())
}

fn build(found: &[PathBuf], partial: &Path) -> Result<(), String> {
   fs::create_dir_all(partial).map_err(|err| failed(partial, &err))?;
   for old in found {
      copy_what_lacks(old, partial, true).map_err(|err| failed(old, &err))?;
      merge_choices(&old.join(CHOICES), &partial.join(CHOICES))?;
   }
   check(found, partial)?;
   let _ = fs::rename(found[0].join(CACHE), partial.join(CACHE));
   let list: String = found
      .iter()
      .map(|old| format!("{}\n", old.display()))
      .collect();
   fs::write(partial.join(MOVED_FROM), list).map_err(|err| failed(partial, &err))
}

fn failed(what: &Path, err: &io::Error) -> String {
   format!("{}: {err}", what.display())
}

fn check(found: &[PathBuf], partial: &Path) -> Result<(), String> {
   for old in found {
      for name in plugin_files(old) {
         if !partial.join("plugins").join(&name).is_file() {
            return Err(format!(
               "{} from {} did not come along",
               Path::new(&name).display(),
               old.display()
            ));
         }
      }
   }
   if found.iter().any(|old| old.join(CHOICES).is_file()) {
      let text = fs::read_to_string(partial.join(CHOICES))
         .map_err(|err| format!("{CHOICES} did not come along: {err}"))?;
      let parsed: serde_json::Value =
         serde_json::from_str(&text).map_err(|err| format!("the merged {CHOICES}: {err}"))?;
      if !parsed.is_object() {
         return Err(format!(
            "{CHOICES} doesn't hold an object after joining both"
         ));
      }
   }
   if found.iter().any(|old| old.join(CONF).is_file()) && !partial.join(CONF).is_file() {
      return Err(format!("{CONF} did not come along"));
   }
   Ok(())
}

fn copy_what_lacks(from: &Path, to: &Path, top: bool) -> io::Result<()> {
   fs::create_dir_all(to)?;
   for entry in fs::read_dir(from)? {
      let entry = entry?;
      let name = entry.file_name();
      if top
         && name.to_str().is_some_and(|name| {
            name == CHOICES
               || LEFT_OUT.contains(&name)
               || name.starts_with("debug-shell-token")
               || name == CACHE
         })
      {
         continue;
      }
      let target = to.join(&name);
      let kind = entry.file_type()?;
      if kind.is_dir() {
         copy_what_lacks(&entry.path(), &target, false)?;
      } else if kind.is_file() && !target.exists() {
         fs::copy(entry.path(), &target)?;
      }
   }
   Ok(())
}

fn merge_choices(old: &Path, merged: &Path) -> Result<(), String> {
   let old_text = match fs::read_to_string(old) {
      Ok(text) => text,
      Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
      Err(err) => return Err(format!("{}: {err}", old.display())),
   };
   let Ok(old_choices) = serde_json::from_str::<serde_json::Value>(&old_text) else {
      return Ok(());
   };
   let result = match fs::read_to_string(merged) {
      Ok(text) => {
         let mut choices: serde_json::Value =
            serde_json::from_str(&text).map_err(|err| format!("{}: {err}", merged.display()))?;
         add_choices(&mut choices, &old_choices);
         choices
      },
      Err(_) => old_choices,
   };
   let text = serde_json::to_string(&result).map_err(|err| err.to_string())?;
   fs::write(merged, text).map_err(|err| format!("{}: {err}", merged.display()))
}

fn add_choices(choices: &mut serde_json::Value, old: &serde_json::Value) {
   let (Some(choices), Some(old)) = (choices.as_object_mut(), old.as_object()) else {
      return;
   };
   let listed =
      |map: &serde_json::Map<String, serde_json::Value>, key: &str| -> Vec<serde_json::Value> {
         map.get(key)
            .and_then(|list| list.as_array())
            .cloned()
            .unwrap_or_default()
      };
   let enabled = listed(choices, "enabled");
   let disabled = listed(choices, "disabled");
   for (key, other) in [("enabled", &disabled), ("disabled", &enabled)] {
      let mut list = listed(choices, key);
      for name in listed(old, key) {
         if !list.contains(&name) && !other.contains(&name) {
            list.push(name);
         }
      }
      choices.insert(key.to_owned(), serde_json::Value::Array(list));
   }
   if let Some(old_settings) = old
      .get("settings")
      .and_then(|settings| settings.as_object())
   {
      let settings = choices
         .entry("settings")
         .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
      if let Some(settings) = settings.as_object_mut() {
         for (plugin, value) in old_settings {
            settings
               .entry(plugin.clone())
               .or_insert_with(|| value.clone());
         }
      }
   }
   for (key, value) in old {
      choices.entry(key.clone()).or_insert_with(|| value.clone());
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   struct Scratch(PathBuf);

   impl Scratch {
      fn new(name: &str) -> Self {
         let dir =
            std::env::temp_dir().join(format!("velacord-data-{name}-{}", std::process::id()));
         let _ = fs::remove_dir_all(&dir);
         fs::create_dir_all(&dir).unwrap();
         Self(dir)
      }

      fn old(
         &self,
         rel: &str,
         plugins: &[&str],
         choices: Option<&str>,
         conf: Option<&str>,
      ) -> PathBuf {
         let dir = self.0.join(rel);
         fs::create_dir_all(dir.join("plugins")).unwrap();
         for name in plugins {
            fs::write(dir.join("plugins").join(name), format!("{rel}:{name}")).unwrap();
         }
         if let Some(choices) = choices {
            fs::write(dir.join(CHOICES), choices).unwrap();
         }
         if let Some(conf) = conf {
            fs::write(dir.join(CONF), conf).unwrap();
         }
         dir
      }
   }

   impl Drop for Scratch {
      fn drop(&mut self) {
         let _ = fs::remove_dir_all(&self.0);
      }
   }

   fn json(path: &Path) -> serde_json::Value {
      serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
   }

   fn touch_later(file: &Path) {
      std::thread::sleep(Duration::from_millis(30));
      let text = fs::read(file).unwrap_or_default();
      fs::write(file, text).unwrap();
   }

   #[test]
   fn a_fresh_install_gets_an_empty_folder() {
      let local = Scratch::new("fresh");
      let current = local.0.join(r"Discord\phoenix\velacord");
      let settled = settle(&local.0, &current).unwrap();
      assert_eq!(settled.home, local.0.join(FOLDER));
      assert!(settled.home.is_dir() && settled.moved.is_empty());
   }

   #[test]
   fn the_one_old_folder_moves_in_with_everything() {
      let local = Scratch::new("one");
      let old = local.old(
         r"Discord\phoenix\velacord",
         &["notes.wasm", "old.js"],
         Some(r#"{"enabled":["notes"],"disabled":["old"],"settings":{"notes":{"x":1}}}"#),
         Some("onboarded=true\nauto_update=false\n"),
      );
      fs::create_dir_all(old.join(r"storage\notes.files")).unwrap();
      fs::write(old.join(r"storage\notes.files\a.txt"), "a").unwrap();
      fs::create_dir_all(old.join(r"cache\wasm")).unwrap();
      fs::write(old.join(r"cache\wasm\notes"), "compiled").unwrap();
      fs::write(old.join("locators.json"), "{}").unwrap();
      fs::write(old.join(STREAK), "2").unwrap();
      fs::write(old.join("last-crash.txt"), "x").unwrap();
      let settled = settle(&local.0, &old).unwrap();
      let home = &settled.home;
      assert_eq!(settled.moved, vec![old.clone()]);
      assert_eq!(
         fs::read_to_string(home.join(r"plugins\notes.wasm")).unwrap(),
         r"Discord\phoenix\velacord:notes.wasm"
      );
      assert!(home.join(r"plugins\old.js").is_file());
      assert_eq!(json(&home.join(CHOICES))["settings"]["notes"]["x"], 1);
      assert_eq!(
         fs::read_to_string(home.join(CONF)).unwrap(),
         "onboarded=true\nauto_update=false\n"
      );
      assert_eq!(
         fs::read_to_string(home.join(r"storage\notes.files\a.txt")).unwrap(),
         "a"
      );
      assert!(home.join(r"cache\wasm\notes").is_file());
      assert!(home.join("locators.json").is_file());
      assert!(!home.join(STREAK).exists() && !home.join("last-crash.txt").exists());
      assert!(
         old.join(r"plugins\notes.wasm").is_file(),
         "the old folder stays until the next start"
      );
   }

   #[test]
   fn the_last_used_folder_wins_and_the_others_fill_gaps() {
      let local = Scratch::new("many");
      let canary = local.old(
         r"DiscordCanary\phoenix\velacord",
         &["a.wasm", "canary-only.wasm"],
         Some(r#"{"enabled":["a","canary-only"],"disabled":[],"settings":{"a":{"from":"canary"},"canary-only":{"x":3}}}"#),
         Some("onboarded=true\nauto_start=false\n"),
      );
      let stable = local.old(
         r"Discord-PhoenixData\velacord",
         &["a.wasm", "b.wasm"],
         Some(r#"{"enabled":["b"],"disabled":["a"],"settings":{"a":{"from":"stable"}}}"#),
         Some("onboarded=true\nauto_start=true\n"),
      );
      touch_later(&stable.join(CHOICES));
      let settled = settle(&local.0, &canary).unwrap();
      let home = &settled.home;
      assert_eq!(settled.moved, vec![stable.clone(), canary.clone()]);
      assert_eq!(
         fs::read_to_string(home.join(r"plugins\a.wasm")).unwrap(),
         r"Discord-PhoenixData\velacord:a.wasm"
      );
      assert!(
         home.join(r"plugins\b.wasm").is_file() && home.join(r"plugins\canary-only.wasm").is_file()
      );
      let choices = json(&home.join(CHOICES));
      assert_eq!(choices["disabled"], serde_json::json!(["a"]));
      assert_eq!(choices["enabled"], serde_json::json!(["b", "canary-only"]));
      assert_eq!(choices["settings"]["a"]["from"], "stable");
      assert_eq!(choices["settings"]["canary-only"]["x"], 3);
      assert_eq!(
         fs::read_to_string(home.join(CONF)).unwrap(),
         "onboarded=true\nauto_start=true\n"
      );
   }

   #[test]
   fn the_old_standalone_folder_is_found_too() {
      let local = Scratch::new("standalone");
      let old = local.old(
         r"DiscordPhoenix\velacord",
         &["x.wasm"],
         Some(r#"{"enabled":["x"]}"#),
         None,
      );
      let current = local.0.join(r"Discord\phoenix\velacord");
      let settled = settle(&local.0, &current).unwrap();
      assert_eq!(settled.moved, vec![old]);
      assert!(settled.home.join(r"plugins\x.wasm").is_file());
   }

   #[test]
   fn a_test_install_with_a_dev_folder_is_left_alone() {
      let local = Scratch::new("dev");
      let dev = local.old(
         r"DiscordVela-PhoenixData\velacord",
         &["t.wasm"],
         Some("{}"),
         None,
      );
      fs::create_dir_all(dev.join(DEV)).unwrap();
      let settled = settle(&local.0, &dev).unwrap();
      assert!(settled.moved.is_empty());
      assert!(!settled.home.join(r"plugins\t.wasm").exists());
      assert!(dev.join(r"plugins\t.wasm").is_file());
   }

   #[test]
   fn once_moved_nothing_moves_again() {
      let local = Scratch::new("again");
      let old = local.old(r"Discord\phoenix\velacord", &["a.wasm"], Some("{}"), None);
      let first = settle(&local.0, &old).unwrap();
      fs::remove_file(first.home.join(r"plugins\a.wasm")).unwrap();
      let second = settle(&local.0, &old).unwrap();
      assert!(second.moved.is_empty());
      assert!(
         !second.home.join(r"plugins\a.wasm").exists(),
         "an uninstalled plugin stays gone"
      );
   }

   #[test]
   fn a_broken_move_changes_nothing_and_tries_again_next_time() {
      let local = Scratch::new("broken");
      let old = local.old(r"Discord\phoenix\velacord", &["a.wasm"], Some("{}"), None);
      fs::write(old.join(r"plugins\b.wasm"), "b").unwrap();
      let locked = fs::OpenOptions::new()
         .read(true)
         .share_mode_none()
         .open(old.join(r"plugins\b.wasm"))
         .unwrap();
      assert!(settle(&local.0, &old).is_err());
      assert!(!local.0.join(FOLDER).exists());
      assert!(
         fs::read_dir(&local.0)
            .unwrap()
            .flatten()
            .all(|entry| { !entry.file_name().to_string_lossy().starts_with(PARTIAL) })
      );
      drop(locked);
      let settled = settle(&local.0, &old).unwrap();
      assert!(settled.home.join(r"plugins\b.wasm").is_file());
   }

   #[test]
   fn a_broken_plugin_choice_file_stops_the_move() {
      let local = Scratch::new("badjson");
      let old = local.old(
         r"Discord\phoenix\velacord",
         &["a.wasm"],
         Some("{not json"),
         None,
      );
      assert!(settle(&local.0, &old).is_err());
      assert!(!local.0.join(FOLDER).exists());
      assert!(old.join(CHOICES).is_file());
   }

   #[test]
   fn old_folders_go_after_the_next_start_unless_used_again() {
      let local = Scratch::new("cleanup");
      let stable = local.old(r"Discord\phoenix\velacord", &["a.wasm"], Some("{}"), None);
      let canary = local.old(
         r"DiscordCanary\phoenix\velacord",
         &["b.wasm"],
         Some("{}"),
         None,
      );
      let settled = settle(&local.0, &stable).unwrap();
      fs::write(local.0.join(r"Discord\phoenix\keep.txt"), "discord's own").unwrap();
      touch_later(&canary.join(CHOICES));
      clean_up(&settled.home);
      assert!(!stable.exists());
      assert!(local.0.join(r"Discord\phoenix\keep.txt").is_file());
      assert!(canary.is_dir(), "a folder used after the move stays");
      assert!(settled.home.join(MOVED_FROM).is_file());
      assert!(
         settled.home.join(r"plugins\a.wasm").is_file()
            && settled.home.join(r"plugins\b.wasm").is_file()
      );
   }

   #[test]
   fn links_and_the_install_folder_are_never_taken_or_removed() {
      let local = Scratch::new("links");
      let launcher = local.0.join(LAUNCHER);
      fs::create_dir_all(&launcher).unwrap();
      fs::write(launcher.join("velacord.exe"), "exe").unwrap();
      fs::write(launcher.join(CONF), "onboarded=true\n").unwrap();
      let linked = std::process::Command::new("cmd")
         .args(["/c", "mklink", "/J"])
         .arg(local.0.join("Anwendungsdaten"))
         .arg(&local.0)
         .output()
         .unwrap();
      assert!(linked.status.success());
      let old = local.old(r"Discord\phoenix\velacord", &["a.wasm"], Some("{}"), None);
      let settled = settle(&local.0, &old).unwrap();
      assert_eq!(settled.moved, vec![old.clone()]);
      fs::write(
         settled.home.join(MOVED_FROM),
         format!(
            "{}\n{}\n",
            local.0.join(r"Anwendungsdaten\velacord").display(),
            launcher.display()
         ),
      )
      .unwrap();
      clean_up(&settled.home);
      assert!(launcher.join("velacord.exe").is_file());
      let _ = fs::remove_dir(local.0.join("Anwendungsdaten"));
   }

   trait ShareNone {
      fn share_mode_none(&mut self) -> &mut Self;
   }

   impl ShareNone for fs::OpenOptions {
      fn share_mode_none(&mut self) -> &mut Self {
         std::os::windows::fs::OpenOptionsExt::share_mode(self, 0)
      }
   }
}
