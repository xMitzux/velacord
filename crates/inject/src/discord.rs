use std::{
   ffi::c_void,
   fs,
   io,
   path::{
      Path,
      PathBuf,
   },
   ptr,
   slice,
};

use misstep::ResultExt as _;

const CLIENTS: [&str; 4] = [
   "Discord.exe",
   "DiscordDevelopment.exe",
   "DiscordCanary.exe",
   "DiscordPTB.exe",
];

pub fn is_client(app: &Path, path: &Path) -> bool {
   let named = path.file_name().is_some_and(|name| {
      CLIENTS.iter().any(|client| name.eq_ignore_ascii_case(client))
         || client(app)
            .and_then(|exe| exe.file_name().map(|exe| exe.eq_ignore_ascii_case(name)))
            .unwrap_or(false)
   });
   named
      && path
         .parent()
         .is_some_and(|dir| dir.as_os_str().eq_ignore_ascii_case(app.as_os_str()))
}

const MANUAL: &str = "manual";
const MANUAL_LABEL: &str = "manual.label";

pub fn client(app: &Path) -> Option<PathBuf> {
   packaged(app).or_else(|| {
      CLIENTS
         .iter()
         .map(|name| app.join(name))
         .filter(|exe| exe.is_file())
         .max_by_key(|exe| installed(exe))
   })
}

pub fn opener(app: &Path) -> Option<PathBuf> {
   let client = client(app)?;
   let stub = saved_path(app).join(client.file_name()?);
   Some(if stub.is_file() { stub } else { client })
}

pub fn phoenix(app: &Path) -> Option<PathBuf> {
   let marked = app.join("discord_media.exe").is_file()
      || app.join("discord-packaging.json").is_file();
   if !marked || app.join("Update.exe").exists() {
      return None;
   }
   client(app)
}

pub fn app_in(dir: &Path) -> Option<PathBuf> {
   let app = dir.join("app");
   if phoenix(&app).is_some() {
      Some(app)
   } else if phoenix(dir).is_some() {
      Some(dir.to_owned())
   } else {
      channel_build(dir)
   }
}

fn channel_build(dir: &Path) -> Option<PathBuf> {
   fs::read_dir(dir)
      .ok()?
      .flatten()
      .filter_map(|entry| {
         let version = crate::channel::build_version(entry.file_name().to_str()?)?;
         Some((version, entry.path()))
      })
      .filter(|(_, app)| phoenix(app).is_some())
      .max_by(|a, b| a.0.cmp(&b.0))
      .map(|(_, app)| app)
}

pub fn data_dir(local: &Path, app: &Path) -> PathBuf {
   crate::channel::data_dir(app).unwrap_or_else(|| local.join("DiscordPhoenix"))
}

pub fn saved_path(app: &Path) -> &Path {
   crate::channel::root(app).unwrap_or(app)
}

pub fn installs(local: &Path) -> Vec<PathBuf> {
   let mut found: Vec<PathBuf> = app_in(&local.join("DiscordPhoenix")).into_iter().collect();
   for root in [local.to_owned(), local.join("Programs")] {
      let Ok(entries) = fs::read_dir(&root) else {
         continue;
      };
      for entry in entries.flatten() {
         let dir = entry.path();
         let versioned = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
               let entry = entry.ok()?;
               let build = crate::channel::build_version(entry.file_name().to_str()?)?;
               let app = entry.path();
               phoenix(&app).map(|_| (build, app))
            })
            .max_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, app)| app);
         for app in app_in(&dir).into_iter().chain(versioned) {
            if !found.contains(&app) {
               found.push(app);
            }
         }
      }
   }
   found
}

pub fn version(exe: &Path) -> Option<String> {
   let parts = installed(exe)?;
   Some(parts.iter().map(ToString::to_string).collect::<Vec<_>>().join("."))
}

fn packaged(app: &Path) -> Option<PathBuf> {
   let json = fs::read_to_string(app.join("discord-packaging.json")).ok()?;
   let (_, rest) = json.split_once("\"runtime_executable\"")?;
   let name = rest
      .trim_start()
      .strip_prefix(':')?
      .trim_start()
      .strip_prefix('"')?;
   let name = &name[..name.find('"')?];
   let exe = app.join(name);
   (Path::new(name).file_name() == Some(name.as_ref()) && exe.is_file()).then_some(exe)
}

pub fn apply(home: &Path, app: &Path) -> misstep::Result<PathBuf> {
   if let Some(root) = crate::channel::root(app) {
      return add_to_channel(home, root, app);
   }
   swap_staged(home, app)?;
   Ok(app.to_owned())
}

fn add_to_channel(home: &Path, root: &Path, app: &Path) -> misstep::Result<PathBuf> {
   let Some((version, staged)) = newest_staged(&home.join("discord")) else {
      return Ok(app.to_owned());
   };
   let newer = client(app)
      .and_then(|exe| installed(&exe))
      .is_none_or(|installed| installed < version);
   let name = version.iter().map(ToString::to_string).collect::<Vec<_>>().join(".");
   let build = root.join(format!("phoenix-{name}"));
   if newer && !build.exists() {
      fs::rename(&staged, &build)
         .with_context(|| format!("Velacord couldn't add Discord {name} next to your Discord"))?;
   } else {
      let _ = fs::remove_dir_all(&staged);
   }
   Ok(app_in(root).unwrap_or_else(|| app.to_owned()))
}

fn swap_staged(home: &Path, app: &Path) -> misstep::Result<()> {
   let dir = home.join("discord");
   let manual = dir.join(MANUAL);
   if manual.is_dir() {
      let old = client(app);
      swap(&manual, app)?;
      if let Some(old) = old
         && client(app).is_some_and(|new| new != old)
      {
         let _ = fs::remove_file(old);
      }
      let _ = fs::remove_dir_all(&manual);
      let _ = fs::remove_file(dir.join(MANUAL_LABEL));
      return carry_login();
   }
   let Some((version, staged)) = newest_staged(&dir) else {
      return Ok(());
   };
   let old = client(app);
   if old
      .as_ref()
      .is_none_or(|exe| installed(exe).is_some_and(|installed| installed < version))
   {
      swap(&staged, app)?;
      if let Some(old) = old
         && client(app).is_some_and(|new| new != old)
      {
         let _ = fs::remove_file(old);
      }
      let _ = fs::remove_dir_all(&staged);
      return carry_login();
   }
   let _ = fs::remove_dir_all(&staged);
   Ok(())
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Credential {
   flags:           u32,
   kind:            u32,
   target_name:     *mut u16,
   comment:         *mut u16,
   last_written:    [u32; 2],
   blob_size:       u32,
   blob:            *mut u8,
   persist:         u32,
   attribute_count: u32,
   attributes:      *mut c_void,
   target_alias:    *mut u16,
   user_name:       *mut u16,
}

const CRED_TYPE_GENERIC: u32 = 1;
const ERROR_NOT_FOUND: i32 = 1168;

#[link(name = "advapi32")]
unsafe extern "system" {
   fn CredEnumerateW(
      filter: *const u16,
      flags: u32,
      count: *mut u32,
      credentials: *mut *mut *mut Credential,
   ) -> i32;
   fn CredReadW(target: *const u16, kind: u32, flags: u32, credential: *mut *mut Credential)
   -> i32;
   fn CredWriteW(credential: *const Credential, flags: u32) -> i32;
   fn CredFree(buffer: *mut c_void);
}

fn carry_login() -> misstep::Result<()> {
   const OLD: &str = ":token.com.discord.libdiscord.storage";
   const NEW: &str = ".integrated";

   let mut count = 0;
   let mut list = ptr::null_mut();
   if unsafe { CredEnumerateW(ptr::null(), 0, &raw mut count, &raw mut list) } == 0 {
      let err = io::Error::last_os_error();
      if err.raw_os_error() == Some(ERROR_NOT_FOUND) {
         return Ok(());
      }
      misstep::bail!("Velacord couldn't read Discord's saved login: {err}");
   }
   let credentials = unsafe { slice::from_raw_parts(list, count as usize) };
   let result = credentials.iter().try_for_each(|&entry| {
      let credential = unsafe { *entry };
      if credential.kind != CRED_TYPE_GENERIC || credential.target_name.is_null() {
         return Ok(());
      }
      let target = unsafe {
         let mut len = 0;
         while *credential.target_name.add(len) != 0 {
            len += 1;
         }
         slice::from_raw_parts(credential.target_name, len)
      };
      if !String::from_utf16_lossy(target).ends_with(OLD) {
         return Ok(());
      }
      let mut renamed: Vec<u16> = target.iter().copied().chain(NEW.encode_utf16()).collect();
      renamed.push(0);
      let mut existing = ptr::null_mut();
      if unsafe { CredReadW(renamed.as_ptr(), CRED_TYPE_GENERIC, 0, &raw mut existing) } != 0 {
         unsafe { CredFree(existing.cast()) };
         return Ok(());
      }
      let copy = Credential {
         target_name: renamed.as_mut_ptr(),
         ..credential
      };
      if unsafe { CredWriteW(&raw const copy, 0) } == 0 {
         return Err(io::Error::last_os_error());
      }
      Ok(())
   });
   unsafe { CredFree(list.cast()) };
   result.map_err(|err| {
      misstep::report!(
         "Velacord installed the Discord update but couldn't carry over your login, so Discord may \
          ask you to sign in again: {err}"
      )
   })
}

fn newest_staged(dir: &Path) -> Option<(Vec<u32>, PathBuf)> {
   fs::read_dir(dir)
      .ok()?
      .flatten()
      .filter(|entry| entry.path().is_dir())
      .filter_map(|entry| Some((parts(entry.file_name().to_str()?)?, entry.path())))
      .max_by(|a, b| a.0.cmp(&b.0))
}

pub fn effective(home: &Path, app: &Path) -> Option<String> {
   let installed = client(app).and_then(|exe| installed(&exe));
   if crate::channel::root(app).is_some() {
      return installed.map(|version| crate::version_info::display(&version));
   }
   let dir = home.join("discord");
   if dir.join(MANUAL).is_dir() {
      return None;
   }
   let staged = newest_staged(&dir).map(|(version, _)| version);
   let version = match (installed, staged) {
      (Some(installed), Some(staged)) => installed.max(staged),
      (installed, staged) => installed.or(staged)?,
   };
   Some(crate::version_info::display(&version))
}

fn swap(staged: &Path, app: &Path) -> misstep::Result<()> {
   let mut files = Vec::new();
   walk(staged, Path::new(""), &mut files)?;
   let mut moved = Vec::<(PathBuf, PathBuf, Option<PathBuf>)>::new();
   let result = files.iter().try_for_each(|rel| -> io::Result<()> {
      let from = staged.join(rel);
      let dest = app.join(rel);
      if let Some(parent) = dest.parent() {
         fs::create_dir_all(parent)?;
      }
      let old = if dest.is_file() {
         let mut old = dest.clone().into_os_string();
         old.push(".velacord-old");
         let old = PathBuf::from(old);
         let _ = fs::remove_file(&old);
         fs::rename(&dest, &old)?;
         Some(old)
      } else {
         None
      };
      if let Err(err) = fs::rename(&from, &dest) {
         if let Some(old) = &old {
            let _ = fs::rename(old, &dest);
         }
         return Err(err);
      }
      moved.push((from, dest, old));
      Ok(())
   });
   if let Err(err) = result {
      let mut stuck = Vec::new();
      for (from, dest, old) in moved.into_iter().rev() {
         let restored = fs::rename(&dest, &from)
            .and_then(|()| old.map_or(Ok(()), |old| fs::rename(old, &dest)));
         if restored.is_err() {
            stuck.push(dest.display().to_string());
         }
      }
      if !stuck.is_empty() {
         misstep::bail!(
            "Velacord couldn't install the Discord update ({err}) or put these files back, so \
             reinstall Discord: {}",
            stuck.join(", ")
         );
      }
      misstep::bail!("Velacord couldn't install the Discord update: {err}");
   }
   for old in moved.into_iter().filter_map(|(_, _, old)| old) {
      let _ = fs::remove_file(old);
   }
   Ok(())
}

fn walk(dir: &Path, rel: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
   for entry in fs::read_dir(dir.join(rel))? {
      let entry = entry?;
      let path = rel.join(entry.file_name());
      if entry.file_type()?.is_dir() {
         walk(dir, &path, files)?;
      } else {
         files.push(path);
      }
   }
   Ok(())
}

fn parts(version: &str) -> Option<Vec<u32>> {
   version.split('.').map(|part| part.parse().ok()).collect()
}

fn installed(exe: &Path) -> Option<Vec<u32>> {
   crate::version_info::of(exe)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn orders_versions() {
      assert!(parts("0.1.0.2383") < parts("0.1.0.2498"));
      assert!(parts("0.1.1.0") > parts("0.1.0.2498"));
      assert!(parts("2.0.100825") > parts("0.1.0.2498"));
      assert!(parts("2.0.131072") > parts("2.0.100825"));
      assert_eq!(parts("0.1.0.2498.partial"), None);
   }

   #[test]
   fn finds_phoenix_installs_only() {
      let local = std::env::temp_dir().join(format!("velacord-installs-{}", std::process::id()));
      let official = local.join("DiscordPhoenix").join("app");
      let script = local.join("Programs").join("Discord Phoenix");
      let squirrel = local.join("DiscordCanary");
      let electron = squirrel.join("app-1.0.9200");
      let canary = squirrel.join("phoenix-2.0.101333");
      let older_canary = squirrel.join("phoenix-2.0.100825");
      let partial = squirrel.join("phoenix-2.0.101334.partial");
      let development = local.join("DiscordDevelopment").join("phoenix-2.0.101056");
      let stable = local.join("Discord").join("phoenix-2.0.100825");
      let ptb = local
         .join("Programs")
         .join("DiscordPTB")
         .join("phoenix-2.0.101056");
      for dir in [
         &official,
         &script,
         &electron,
         &canary,
         &older_canary,
         &partial,
         &development,
         &stable,
         &ptb,
      ] {
         fs::create_dir_all(dir).unwrap();
      }
      for exe in [
         official.join("Discord.exe"),
         official.join("discord_media.exe"),
         script.join("DiscordDevelopment.exe"),
         script.join("discord-packaging.json"),
         squirrel.join("DiscordCanary.exe"),
         squirrel.join("Update.exe"),
         electron.join("DiscordCanary.exe"),
         canary.join("DiscordCanary.exe"),
         canary.join("discord-packaging.json"),
         older_canary.join("DiscordCanary.exe"),
         older_canary.join("discord_media.exe"),
         partial.join("DiscordCanary.exe"),
         partial.join("discord_media.exe"),
         development.join("DiscordDevelopment.exe"),
         development.join("discord_media.exe"),
         stable.join("Discord.exe"),
         stable.join("discord_media.exe"),
         ptb.join("DiscordPTB.exe"),
         ptb.join("discord_media.exe"),
      ] {
         fs::write(exe, "").unwrap();
      }
      let mut found = installs(&local);
      assert_eq!(found.first(), Some(&official));
      found.sort_unstable();
      let mut expected = [
         official,
         script,
         canary,
         development,
         stable,
         ptb,
      ];
      expected.sort_unstable();
      assert_eq!(found, expected);
      assert_eq!(phoenix(&electron), None);
      assert_eq!(phoenix(&squirrel), None);
      fs::remove_dir_all(local).unwrap();
   }

   #[test]
   fn finds_channel_installs_newest_build() {
      let local = std::env::temp_dir().join(format!("velacord-channels-{}", std::process::id()));
      let canary = local.join("DiscordCanary");
      let (old, new) = (canary.join("phoenix-2.0.101209"), canary.join("phoenix-2.0.101223"));
      let electron = canary.join("app-1.0.1413");
      let ptb = local.join("DiscordPTB");
      for dir in [&old, &new, &electron, &ptb.join("app-1.0.1237")] {
         fs::create_dir_all(dir).unwrap();
      }
      for file in [
         canary.join("Update.exe"),
         old.join("DiscordCanary.exe"),
         old.join("discord_media.exe"),
         new.join("DiscordCanary.exe"),
         new.join("discord_media.exe"),
         electron.join("DiscordCanary.exe"),
         ptb.join("Update.exe"),
      ] {
         fs::write(file, "").unwrap();
      }
      assert_eq!(installs(&local).first(), Some(&new));
      assert_eq!(app_in(&canary), Some(new.clone()));
      assert_eq!(app_in(&new), Some(new.clone()));
      assert_eq!(crate::channel::root(&new), Some(canary.as_path()));
      assert_eq!(saved_path(&new), canary);
      assert_eq!(data_dir(&local, &new), canary.join("phoenix"));
      let moved = local.join("DiscordCanary-PhoenixData");
      fs::create_dir_all(&moved).unwrap();
      assert_eq!(data_dir(&local, &new), moved);
      assert_eq!(
         data_dir(&local, &local.join(r"DiscordPhoenix\app")),
         local.join("DiscordPhoenix")
      );
      fs::create_dir_all(canary.join("phoenix-2.0.101300.partial")).unwrap();
      assert_eq!(app_in(&canary), Some(new));
      let lone = local.join("phoenix-2.0.1");
      fs::create_dir_all(&lone).unwrap();
      fs::write(lone.join("DiscordCanary.exe"), "").unwrap();
      fs::write(lone.join("discord_media.exe"), "").unwrap();
      assert_eq!(crate::channel::root(&lone), None);
      assert_eq!(saved_path(&lone), lone);
      fs::remove_dir_all(local).unwrap();
   }

   #[test]
   fn swaps_in_a_staged_build() {
      let root = std::env::temp_dir().join(format!("velacord-swap-{}", std::process::id()));
      let (staged, app) = (root.join("staged"), root.join("app"));
      fs::create_dir_all(staged.join("modules")).unwrap();
      fs::create_dir_all(&app).unwrap();
      fs::write(staged.join("Discord.exe"), "new").unwrap();
      fs::write(staged.join("modules").join("a.dll"), "added").unwrap();
      fs::write(app.join("Discord.exe"), "old").unwrap();
      fs::write(app.join("kept.txt"), "kept").unwrap();
      swap(&staged, &app).unwrap();
      assert_eq!(client(&app), Some(app.join("Discord.exe")));
      assert_eq!(fs::read_to_string(app.join("Discord.exe")).unwrap(), "new");
      assert_eq!(
         fs::read_to_string(app.join("modules").join("a.dll")).unwrap(),
         "added"
      );
      assert_eq!(fs::read_to_string(app.join("kept.txt")).unwrap(), "kept");
      assert!(!app.join("Discord.exe.velacord-old").exists());
      fs::remove_dir_all(root).unwrap();
   }

   #[test]
   fn adds_a_newer_build_next_to_a_channel_install() {
      let root = std::env::temp_dir().join(format!("velacord-channel-add-{}", std::process::id()));
      let (home, channel) = (root.join("home"), root.join("Discord"));
      let app = channel.join("phoenix-2.0.1");
      let staged = home.join("discord").join("99.0.0.0");
      fs::create_dir_all(&app).unwrap();
      fs::create_dir_all(&staged).unwrap();
      fs::write(channel.join("Update.exe"), "").unwrap();
      let stand_in = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
         .join("System32")
         .join("kernel32.dll");
      for dir in [&app, &staged] {
         fs::copy(&stand_in, dir.join("Discord.exe")).unwrap();
         fs::write(dir.join("discord_media.exe"), "").unwrap();
      }
      let added = apply(&home, &app).unwrap();
      assert_eq!(added, channel.join("phoenix-99.0.0.0"));
      assert!(added.join("Discord.exe").is_file());
      assert!(app.join("Discord.exe").is_file());
      assert!(!staged.exists());
      fs::remove_dir_all(root).unwrap();
   }

   #[test]
   fn replaces_a_renamed_client() {
      let root = std::env::temp_dir().join(format!("velacord-rename-{}", std::process::id()));
      let (home, app) = (root.join("home"), root.join("app"));
      let staged = home.join("discord").join("99.0.0.0");
      fs::create_dir_all(&staged).unwrap();
      fs::create_dir_all(&app).unwrap();
      let stand_in = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
         .join("System32")
         .join("kernel32.dll");
      fs::copy(&stand_in, staged.join("DiscordDevelopment.exe")).unwrap();
      fs::copy(&stand_in, app.join("Discord.exe")).unwrap();
      apply(&home, &app).unwrap();
      assert!(!app.join("Discord.exe").exists());
      assert_eq!(client(&app), Some(app.join("DiscordDevelopment.exe")));
      fs::write(app.join("DiscordPTB.exe"), "").unwrap();
      fs::write(
         app.join("discord-packaging.json"),
         r#"{"channel": "ptb", "runtime_executable": "DiscordPTB.exe", "version": 1}"#,
      )
      .unwrap();
      assert_eq!(client(&app), Some(app.join("DiscordPTB.exe")));
      fs::write(
         app.join("discord-packaging.json"),
         r#"{"runtime_executable": "..\x.exe"}"#,
      )
      .unwrap();
      assert_eq!(client(&app), Some(app.join("DiscordDevelopment.exe")));
      fs::remove_dir_all(root).unwrap();
   }

   #[test]
   fn manual_build_bypasses_downgrade_guard() {
      let root = std::env::temp_dir().join(format!("velacord-manual-{}", std::process::id()));
      let (home, app) = (root.join("home"), root.join("app"));
      let staged = home.join("discord").join(MANUAL);
      fs::create_dir_all(&staged).unwrap();
      fs::create_dir_all(&app).unwrap();
      let stand_in = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
         .join("System32")
         .join("kernel32.dll");
      fs::copy(&stand_in, app.join("DiscordDevelopment.exe")).unwrap();
      fs::write(staged.join("DiscordCanary.exe"), "canary-build").unwrap();
      fs::write(
         staged.join("discord-packaging.json"),
         r#"{"channel": "canary", "runtime_executable": "DiscordCanary.exe"}"#,
      )
      .unwrap();
      fs::write(home.join("discord").join(MANUAL_LABEL), "canary 2.0.100809").unwrap();

      apply(&home, &app).unwrap();

      assert!(!app.join("DiscordDevelopment.exe").exists());
      assert_eq!(client(&app), Some(app.join("DiscordCanary.exe")));
      assert_eq!(
         fs::read_to_string(app.join("DiscordCanary.exe")).unwrap(),
         "canary-build"
      );
      assert!(!staged.exists());
      assert!(!home.join("discord").join(MANUAL_LABEL).exists());
      fs::remove_dir_all(root).unwrap();
   }
}
