use std::{
   collections::BTreeMap,
   path::Path,
   sync::{
      Mutex,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_runtime::update::{
   self,
   Update,
   VERSION,
};
use phoenix_ui_desktop::{
   alert,
   confirm,
};

use crate::managed;

const TITLE: &str = "Velacord - Patch Error";

static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn start() {
   if RUNNING.swap(true, Ordering::AcqRel) {
      return;
   }
   let _ = std::thread::Builder::new()
      .name("velacord-recovery".to_owned())
      .spawn(run);
}

fn run() {
   let failed = crate::health::snapshot()
      .critical_failures()
      .iter()
      .map(|patch| {
         format!(
            "- {}: {}",
            patch.name,
            patch.error.as_deref().unwrap_or("failed")
         )
      })
      .collect::<Vec<_>>()
      .join("\n");
   if let managed::Loader::Development(path) = managed::loader() {
      let from = path
         .as_ref()
         .map_or_else(String::new, |path| format!(" ({})", path.display()));
      alert(
         TITLE,
         &format!(
            "Velacord {VERSION} could not patch this Discord build:\n\n{failed}\n\nThis is a \
             development build{from}, which Velacord does not update. Build a newer one, or start \
             Discord through the installed Velacord launcher."
         ),
      );
      return;
   }
   let asked = format!(
      "Velacord {VERSION} could not patch this Discord build:\n\n{failed}\n\nDiscord most likely \
       updated before Velacord did. Check for a Velacord update and install it now?"
   );
   if !confirm(TITLE, &asked) {
      log::info!("recovery: update declined");
      return;
   }
   let update = match update::check_blocking() {
      Ok(update) => update,
      Err(err) => {
         log::info!("recovery: update check: {err}");
         alert(
            TITLE,
            "Couldn't reach the Velacord update server right now.\n\nCheck your internet \
             connection and try again later from the Velacord tray menu.",
         );
         return;
      },
   };
   let Some((version, update)) = update.and_then(|update| Some((update.loader.clone()?, update)))
   else {
      alert(
         TITLE,
         &format!(
            "Velacord {VERSION} is already the latest release. Discord likely updated before a \
             Velacord build for it shipped.\n\nUntil one does, start Velacord in access-gate-only \
             mode (--gate-only) to use Discord without plugins, or wait for an update."
         ),
      );
      return;
   };
   if let Err(err) = install_loader(&version, &update) {
      log::error!("recovery: {err}");
      alert(
         TITLE,
         &format!("Installing Velacord {version} failed: {err}"),
      );
      return;
   }
   let failed_plugins = update::stage_plugins(&version, &update);
   if !failed_plugins.is_empty() {
      log::warn!(
         "recovery: plugins not staged: {}",
         failed_plugins.join("; ")
      );
   }
   refresh_launcher();
   log::info!("recovery: installed Velacord {version}, restarting");
   if let Err(err) = restart() {
      alert(
         TITLE,
         &format!(
            "Velacord updated to {version}, but Discord could not be restarted ({err}). Quit \
             Discord and open Velacord again."
         ),
      );
   }
}

pub fn restart() -> Result<(), String> {
   let launcher = phoenix_ui_desktop::launcher().ok_or("the Velacord launcher is not installed")?;
   spawn_after_exit(&launcher, std::process::id())
      .map_err(|err| format!("{}: {err}", launcher.display()))?;
   std::process::exit(0);
}

#[cfg(windows)]
pub fn restart_in_background() -> Result<(), String> {
   use std::os::windows::process::CommandExt as _;

   let launcher = std::env::var_os("VELACORD_RESTART_EXE")
      .map(std::path::PathBuf::from)
      .filter(|path| path.is_file())
      .or_else(phoenix_ui_desktop::launcher)
      .ok_or("the Velacord launcher is not installed")?;
   let mut command = std::process::Command::new(&launcher);
   command.arg("--wait-pid").arg(std::process::id().to_string());
   match std::env::var_os("VELACORD_RESTART_ARGS").filter(|args| !args.is_empty()) {
      Some(args) => command.raw_arg(args),
      None => command.arg("--"),
   };
   command.arg("--start-minimized");
   command
      .spawn()
      .map_err(|err| format!("{}: {err}", launcher.display()))?;
   log::info!("restarting Discord in the tray");
   std::process::exit(0);
}

#[cfg(windows)]
fn spawn_after_exit(launcher: &Path, pid: u32) -> std::io::Result<()> {
   std::process::Command::new(launcher)
      .arg("--wait-pid")
      .arg(pid.to_string())
      .spawn()
      .map(drop)
}

#[cfg(unix)]
fn spawn_after_exit(launcher: &Path, pid: u32) -> std::io::Result<()> {
   use std::{
      os::unix::process::CommandExt as _,
      process::{
         Command,
         Stdio,
      },
   };

   let script = if cfg!(target_os = "macos") {
      r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; exec /usr/bin/open -n -a "$2""#
   } else {
      r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; exec "$2""#
   };
   Command::new("/bin/sh")
      .args(["-c", script, "_"])
      .arg(pid.to_string())
      .arg(launcher)
      .env_remove("LD_PRELOAD")
      .env_remove("DYLD_INSERT_LIBRARIES")
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .process_group(0)
      .spawn()
      .map(drop)
}

pub fn refresh_launcher() {
   match update_launcher(&update::launcher_crcs()) {
      Ok(true) => log::info!("launcher: replaced with the site's"),
      Ok(false) => {},
      Err(err) => log::warn!("launcher: {err}"),
   }
}

pub fn update_launcher(crcs: &BTreeMap<String, u32>) -> Result<bool, String> {
   static ONE: Mutex<()> = Mutex::new(());
   let Some(&expected) = crcs.get(LAUNCHER) else {
      return Ok(false);
   };
   let Some(loader) = managed::managed() else {
      return Ok(false);
   };
   let home = loader
      .parent()
      .ok_or("the loader path has no parent directory")?;
   let launcher = phoenix_ui_desktop::launcher().ok_or("the Velacord launcher is not installed")?;
   let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
   replace_launcher(home, &launcher, expected)
}

#[cfg(all(windows, target_arch = "x86_64"))]
const LAUNCHER: &str = "velacord-windows-x86_64.exe";
#[cfg(all(windows, target_arch = "aarch64"))]
const LAUNCHER: &str = "velacord-windows-aarch64.exe";
#[cfg(target_os = "linux")]
const LAUNCHER: &str = "velacord-linux.sh";
#[cfg(target_os = "macos")]
const LAUNCHER: &str = "velacord-macos.sh";

#[cfg(windows)]
fn replace_launcher(_home: &Path, launcher: &Path, expected: u32) -> Result<bool, String> {
   let have =
      std::fs::read(launcher).map_err(|err| format!("read {}: {err}", launcher.display()))?;
   if crc32fast::hash(&have) == expected {
      return Ok(false);
   }
   let bytes = update::download_released(LAUNCHER, b"MZ", expected)?;
   swap(launcher, &bytes)?;
   let _ = std::fs::remove_file(launcher.with_file_name("velacord.exe.old"));
   Ok(true)
}

#[cfg(unix)]
fn replace_launcher(home: &Path, launcher: &Path, expected: u32) -> Result<bool, String> {
   use std::process::{
      Command,
      Stdio,
   };

   let have = std::fs::read_to_string(home.join("installer.crc")).unwrap_or_default();
   if have.trim() == expected.to_string() {
      return Ok(false);
   }
   let script = if cfg!(target_os = "macos") {
      let contents = launcher.join("Contents");
      if !writable(&contents) || !writable(&contents.join("MacOS")) {
         return Ok(false);
      }
      contents.join("MacOS/velacord")
   } else {
      if !launcher.parent().is_some_and(writable) {
         return Ok(false);
      }
      launcher.to_path_buf()
   };
   let text = std::fs::read_to_string(&script)
      .map_err(|err| format!("read {}: {err}", script.display()))?;
   let discord = script_value(&text, "discord")
      .ok_or_else(|| format!("{} names no Discord", script.display()))?;
   let bytes = update::download_verified(LAUNCHER, b"#!/bin/sh", expected)?;
   let tmp = home.join(format!("installer.{}.sh", std::process::id()));
   std::fs::write(&tmp, &bytes).map_err(|err| format!("write {}: {err}", tmp.display()))?;
   let mut command = Command::new("/bin/sh");
   command
      .arg(&tmp)
      .arg("--launcher-only")
      .arg(&discord)
      .env_remove("LD_PRELOAD")
      .env_remove("DYLD_INSERT_LIBRARIES")
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null());
   if let Some(site) = script_value(&text, "site") {
      command.env("VELACORD_SITE", site);
   }
   let status = command.status();
   let _ = std::fs::remove_file(&tmp);
   match status {
      Ok(status) if status.success() => Ok(true),
      Ok(status) => Err(format!("the launcher installer failed ({status})")),
      Err(err) => Err(format!("run the launcher installer: {err}")),
   }
}

#[cfg(unix)]
fn writable(dir: &Path) -> bool {
   use std::os::unix::ffi::OsStrExt as _;

   std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|path| {
      unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
   })
}

#[cfg(any(unix, test))]
pub fn script_value(script: &str, key: &str) -> Option<String> {
   let mut rest = script
      .lines()
      .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))?;
   let mut value = String::new();
   while !rest.is_empty() {
      if let Some(after) = rest.strip_prefix("\\'") {
         value.push('\'');
         rest = after;
         continue;
      }
      let inner = rest.strip_prefix('\'')?;
      let end = inner.find('\'')?;
      value.push_str(&inner[..end]);
      rest = &inner[end + 1..];
   }
   Some(value)
}

#[cfg(unix)]
fn swap_in(
   dest: &Path,
   bytes: &[u8],
   prepare: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
   let name = dest.file_name().ok_or("the loader path has no file name")?;
   let tmp = dest.with_file_name(format!(
      "{}.next.{}",
      name.to_string_lossy(),
      std::process::id()
   ));
   std::fs::write(&tmp, bytes).map_err(|err| format!("write {}: {err}", tmp.display()))?;
   let swapped = prepare(&tmp).and_then(|()| {
      std::fs::rename(&tmp, dest).map_err(|err| format!("replace {}: {err}", dest.display()))
   });
   if swapped.is_err() {
      let _ = std::fs::remove_file(&tmp);
   }
   swapped
}

pub fn install_loader(version: &str, update: &Update) -> Result<(), String> {
   let Some(dest) = managed::managed() else {
      return Err(match managed::loader() {
         managed::Loader::Development(Some(path)) => {
            format!(
               "{} was not installed by the Velacord launcher, so it is left alone",
               path.display()
            )
         },
         _ => "this loader was not installed by the Velacord launcher".to_owned(),
      });
   };
   let stamp = dest.with_file_name(managed::STAMP);
   let bytes = update::download_loader(ASSET, MAGIC, version, update)?;
   swap(dest, &bytes)?;
   std::fs::write(&stamp, format!("{version}\n"))
      .map_err(|err| format!("write {}: {err}", stamp.display()))?;
   managed::record_installed(dest, version);
   Ok(())
}

pub fn installs_loader() -> bool {
   managed::managed().is_some()
}

#[cfg(all(windows, target_arch = "x86_64"))]
const ASSET: &str = "phoenix-windows-x86_64.dll";
#[cfg(all(windows, target_arch = "aarch64"))]
const ASSET: &str = "phoenix-windows-aarch64.dll";
#[cfg(windows)]
const MAGIC: &[u8] = b"MZ";

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const ASSET: &str = "libphoenix-linux-x86_64.so";
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const ASSET: &str = "libphoenix-linux-aarch64.so";
#[cfg(target_os = "linux")]
const MAGIC: &[u8] = b"\x7fELF";

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const ASSET: &str = "libphoenix-macos-arm64.dylib";
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
const ASSET: &str = "libphoenix-macos-x86_64.dylib";
#[cfg(target_os = "macos")]
const MAGIC: &[u8] = &[0xCF, 0xFA, 0xED, 0xFE];

#[cfg(target_os = "linux")]
fn swap(dest: &Path, bytes: &[u8]) -> Result<(), String> {
   swap_in(dest, bytes, |_| Ok(()))
}

#[cfg(target_os = "macos")]
fn swap(dest: &Path, bytes: &[u8]) -> Result<(), String> {
   swap_in(dest, bytes, |tmp| {
      let signed = std::process::Command::new("/usr/bin/codesign")
         .env_remove("DYLD_INSERT_LIBRARIES")
         .args(["--force", "--sign", "-"])
         .arg(tmp)
         .status()
         .is_ok_and(|status| status.success());
      if signed {
         Ok(())
      } else {
         Err("codesign failed".to_owned())
      }
   })
}

#[cfg(windows)]
fn swap(dest: &Path, bytes: &[u8]) -> Result<(), String> {
   let name = dest
      .file_name()
      .ok_or("the loader path has no file name")?
      .to_string_lossy();
   let fresh = dest.with_file_name(format!("{name}.{}.new", std::process::id()));
   let old = dest.with_file_name(format!("{name}.old"));
   std::fs::write(&fresh, bytes).map_err(|err| format!("write {}: {err}", fresh.display()))?;
   let _ = std::fs::remove_file(&old);
   if let Err(err) = std::fs::rename(dest, &old) {
      let _ = std::fs::remove_file(&fresh);
      return Err(format!("move {} aside: {err}", dest.display()));
   }
   if let Err(err) = std::fs::rename(&fresh, dest) {
      let _ = std::fs::remove_file(&fresh);
      let restored = std::fs::rename(&old, dest).is_ok();
      return Err(format!(
         "replace {}: {err}{}",
         dest.display(),
         if restored {
            ""
         } else {
            " (the old loader is at .old)"
         }
      ));
   }
   Ok(())
}

#[cfg(test)]
mod tests {
   #[test]
   fn reads_values_from_generated_launchers() {
      let linux = "#!/bin/sh\nhome='/home/a/.local/share/velacord'\nsite='https://assets.velacord.dev'\n\
                   fetch() { curl; }\ndiscord='/home/a/Apps/it'\\''s Discord.AppImage'\npids= velacord=\n";
      assert_eq!(
         super::script_value(linux, "discord").as_deref(),
         Some("/home/a/Apps/it's Discord.AppImage")
      );
      assert_eq!(
         super::script_value(linux, "site").as_deref(),
         Some("https://assets.velacord.dev")
      );
      let macos = "#!/bin/sh\nhome='/Users/a/Library/Application \
                   Support/Velacord'\ndiscord='/Applications/Discord \
                   Phoenix.app'\ncopy=\"$home/Velacord.app\"\n      source=$discord\n";
      assert_eq!(
         super::script_value(macos, "discord").as_deref(),
         Some("/Applications/Discord Phoenix.app")
      );
      assert_eq!(super::script_value(macos, "missing"), None);
      assert_eq!(
         super::script_value("discord=$(q \"$discord\")\n", "discord"),
         None
      );
   }
}
