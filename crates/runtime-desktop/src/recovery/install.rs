use std::{
   fs,
   io::ErrorKind,
   path::{
      Path,
      PathBuf,
   },
   process,
   sync::Mutex,
};

use phoenix_runtime::update::{
   self,
   Update,
};

use crate::{
   detour::X86_CODE,
   managed::{
      self,
      Loader,
   },
   switches::locked,
};

struct Files {
   launcher: &'static str,
   loader:   &'static str,
   marked:   &'static [u8],
}

const FILES: Files = if cfg!(windows) {
   Files {
      launcher: if X86_CODE {
         "velacord-windows-x86_64.exe"
      } else {
         "velacord-windows-aarch64.exe"
      },
      loader:   if X86_CODE {
         "phoenix-windows-x86_64.dll"
      } else {
         "phoenix-windows-aarch64.dll"
      },
      marked:   b"MZ",
   }
} else if cfg!(target_os = "linux") {
   Files {
      launcher: "velacord-linux.sh",
      loader:   if X86_CODE {
         "libphoenix-linux-x86_64.so"
      } else {
         "libphoenix-linux-aarch64.so"
      },
      marked:   b"\x7FELF",
   }
} else {
   Files {
      launcher: "velacord-macos.sh",
      loader:   if X86_CODE {
         "libphoenix-macos-x86_64.dylib"
      } else {
         "libphoenix-macos-arm64.dylib"
      },
      marked:   b"\xCF\xFA\xED\xFE",
   }
};

pub fn installs_loader() -> bool {
   managed::managed().is_some()
}

pub fn install_loader(version: &str, update: &Update) -> Result<(), String> {
   let loader = match managed::loader() {
      Loader::Managed(loader) => loader,
      Loader::Development(None) => {
         return Err("this loader was not installed by the Velacord launcher".to_owned());
      },
      Loader::Development(Some(path)) => {
         return Err(format!(
            "{} was not installed by the Velacord launcher, so it is left alone",
            path.display()
         ));
      },
   };
   let bytes = update::download_core(update, version, FILES.loader, FILES.marked)?;
   put(loader, &bytes)?;
   let stamp = loader.with_file_name(managed::STAMP);
   fs::write(&stamp, format!("{version}\n")).map_err(|err| failed("write", &stamp, err))?;
   managed::record_installed(loader, version);
   Ok(())
}

pub fn refresh_launcher() {
   match update_launcher() {
      Ok(true) => log::info!("launcher: replaced with the site's"),
      Ok(false) => {},
      Err(err) => log::warn!("launcher: {err}"),
   }
}

fn update_launcher() -> Result<bool, String> {
   static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

   let listed = update::launcher_crcs();
   let (Some(&crc), Some(loader)) = (listed.get(FILES.launcher), managed::managed()) else {
      return Ok(false);
   };
   let home = loader
      .parent()
      .ok_or("the loader path has no parent directory")?;
   let launcher = phoenix_ui_desktop::launcher().ok_or("the Velacord launcher is not installed")?;
   let _updating = locked(&ONE_AT_A_TIME);
   replace_launcher(home, &launcher, crc)
}

#[cfg(windows)]
fn replace_launcher(_home: &Path, launcher: &Path, crc: u32) -> Result<bool, String> {
   let installed = fs::read(launcher).map_err(|err| failed("read", launcher, err))?;
   if crc32fast::hash(&installed) == crc {
      return Ok(false);
   }
   let bytes = update::download_released(FILES.launcher, FILES.marked, crc)?;
   put(launcher, &bytes)?;
   remove(&beside(launcher, "old"));
   Ok(true)
}

#[cfg(unix)]
fn replace_launcher(home: &Path, launcher: &Path, crc: u32) -> Result<bool, String> {
   let installed = fs::read_to_string(home.join("installer.crc"));
   if installed.is_ok_and(|installed| installed.trim().parse() == Ok(crc)) {
      return Ok(false);
   }
   let (script, folders) = if cfg!(target_os = "macos") {
      let contents = launcher.join("Contents");
      let programs = contents.join("MacOS");
      (programs.join("velacord"), vec![contents, programs])
   } else {
      let folder = launcher.parent().map(Path::to_path_buf);
      (launcher.to_path_buf(), vec![folder.unwrap_or_default()])
   };
   if !folders.iter().all(|folder| is_writable(folder)) {
      return Ok(false);
   }
   let text = fs::read_to_string(&script).map_err(|err| failed("read", &script, err))?;
   let discord = script_value(&text, "discord")
      .ok_or_else(|| format!("{} names no Discord", script.display()))?;

   let bytes = update::download_verified(FILES.launcher, b"#!/bin/sh", crc)?;
   let installer = home.join(format!("installer.{}.sh", process::id()));
   fs::write(&installer, bytes).map_err(|err| failed("write", &installer, err))?;
   let mut command = crate::restart::shell();
   command.arg(&installer).args(["--launcher-only", &discord]);
   if let Some(site) = script_value(&text, "site") {
      command.env("VELACORD_SITE", site);
   }
   let ended = command.status();
   remove(&installer);
   match ended.map_err(|err| format!("run the launcher installer: {err}"))? {
      status if status.success() => Ok(true),
      status => Err(format!("the launcher installer failed ({status})")),
   }
}

#[cfg(unix)]
fn is_writable(folder: &Path) -> bool {
   use std::{
      ffi::CString,
      os::unix::ffi::OsStrExt as _,
   };

   let folder = CString::new(folder.as_os_str().as_bytes());
   folder.is_ok_and(|folder| unsafe { libc::access(folder.as_ptr(), libc::W_OK) } == 0)
}

#[cfg(any(unix, test))]
pub fn script_value(script: &str, name: &str) -> Option<String> {
   let mut values = script.lines().filter_map(|line| line.split_once('='));
   let (_, mut quoted) = values.find(|(key, _)| *key == name)?;
   let mut value = String::new();
   while !quoted.is_empty() {
      if let Some(rest) = quoted.strip_prefix(r"\'") {
         value.push('\'');
         quoted = rest;
      } else {
         let (plain, rest) = quoted.strip_prefix('\'')?.split_once('\'')?;
         value.push_str(plain);
         quoted = rest;
      }
   }
   Some(value)
}

fn put(file: &Path, bytes: &[u8]) -> Result<(), String> {
   let draft = beside(file, &format!("{}.new", process::id()));
   let put = fs::write(&draft, bytes)
      .map_err(|err| failed("write", &draft, err))
      .and_then(|()| sign(&draft))
      .and_then(|()| swap(&draft, file));
   if put.is_err() {
      remove(&draft);
   }
   put
}

#[cfg(windows)]
fn swap(draft: &Path, file: &Path) -> Result<(), String> {
   let old = beside(file, "old");
   remove(&old);
   fs::rename(file, &old).map_err(|err| format!("move {} aside: {err}", file.display()))?;
   fs::rename(draft, file).map_err(|err| {
      let back = fs::rename(&old, file);
      let note = back.map_or(" (the old loader is at .old)", |()| "");
      failed("replace", file, err) + note
   })
}

#[cfg(unix)]
fn swap(draft: &Path, file: &Path) -> Result<(), String> {
   fs::rename(draft, file).map_err(|err| failed("replace", file, err))
}

#[cfg(target_os = "macos")]
fn sign(draft: &Path) -> Result<(), String> {
   let mut command = process::Command::new("/usr/bin/codesign");
   let command = command.env_remove("DYLD_INSERT_LIBRARIES");
   let ended = command.args(["--force", "--sign", "-"]).arg(draft).status();
   match ended {
      Ok(status) if status.success() => Ok(()),
      _ => Err("codesign failed".to_owned()),
   }
}

#[cfg(not(target_os = "macos"))]
#[expect(
   clippy::unnecessary_wraps,
   reason = "only macOS wants a signature, and signing can fail"
)]
const fn sign(_draft: &Path) -> Result<(), String> {
   Ok(())
}

fn beside(file: &Path, ending: &str) -> PathBuf {
   let mut name = file.as_os_str().to_owned();
   name.push(".");
   name.push(ending);
   name.into()
}

fn remove(file: &Path) {
   match fs::remove_file(file) {
      Err(err) if err.kind() != ErrorKind::NotFound => {
         log::debug!("{} stays: {err}", file.display());
      },
      _ => {},
   }
}

fn failed(what: &str, file: &Path, err: impl std::fmt::Display) -> String {
   format!("{what} {}: {err}", file.display())
}

#[cfg(test)]
mod tests {
   use std::env;

   use super::*;

   #[test]
   fn values_are_read_from_the_launcher_script() {
      let linux = "#!/bin/sh\nhome='/home/a/.local/share/velacord'\n\
                   site='https://assets.velacord.dev'\nfetch() { curl; }\n\
                   discord='/home/a/Apps/it'\\''s Discord.AppImage'\npids= velacord=\n";
      let value = |name| script_value(linux, name);
      assert_eq!(
         value("discord").as_deref(),
         Some("/home/a/Apps/it's Discord.AppImage")
      );
      assert_eq!(
         value("site").as_deref(),
         Some("https://assets.velacord.dev")
      );
      assert_eq!(value("missing"), None);
      let mac = "#!/bin/sh\ndiscord='/Applications/Discord \
                 Phoenix.app'\ncopy=\"$home/Velacord.app\"\n      source=$discord\n";
      assert_eq!(
         script_value(mac, "discord").as_deref(),
         Some("/Applications/Discord Phoenix.app")
      );
      assert_eq!(script_value(mac, "source"), None);
      assert_eq!(script_value("discord=$(q \"$discord\")\n", "discord"), None);
      assert_eq!(script_value("discord='open\n", "discord"), None);
   }

   #[test]
   fn a_file_is_swapped_whole() {
      let folder = env::temp_dir().join(format!("velacord-swap-{}", process::id()));
      fs::create_dir_all(&folder).unwrap();
      let file = folder.join("loader.bin");
      fs::write(&file, "one").unwrap();
      if cfg!(target_os = "macos") {
         return;
      }
      for text in ["two", "three"] {
         put(&file, text.as_bytes()).unwrap();
         assert_eq!(fs::read_to_string(&file).unwrap(), text);
      }
      let left = fs::read_dir(&folder).unwrap().count();
      assert_eq!(left, if cfg!(windows) { 2 } else { 1 });
      if cfg!(windows) {
         assert_eq!(fs::read_to_string(beside(&file, "old")).unwrap(), "two");
      }

      let gone = folder.join("not there").join("loader.bin");
      assert!(put(&gone, b"x").unwrap_err().starts_with("write "));
      if cfg!(windows) {
         let never = folder.join("never.bin");
         assert!(put(&never, b"x").unwrap_err().contains("aside"));
         assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
      }
      fs::remove_dir_all(folder).unwrap();
   }
}
