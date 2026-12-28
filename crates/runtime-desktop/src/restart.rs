#[cfg(windows)] pub mod redirect;

use std::{
   io,
   path::Path,
   process::{
      self,
      Command,
   },
};

pub fn restart() -> Result<(), String> {
   let launcher = phoenix_ui_desktop::launcher().ok_or("the Velacord launcher is not installed")?;
   leave_to(&launcher, once_we_are_gone(&launcher))
}

#[cfg(windows)]
pub fn restart_in_background() -> Result<(), String> {
   use std::os::windows::process::CommandExt as _;

   let launcher = redirect::own_launcher().ok_or("the Velacord launcher is not installed")?;
   let mut command = once_we_are_gone(&launcher);
   match redirect::own_arguments() {
      Some(arguments) => command.raw_arg(arguments),
      None => command.arg("--"),
   };
   command.arg("--start-minimized");
   log::info!("restarting Discord in the tray");
   leave_to(&launcher, command)
}

fn leave_to(launcher: &Path, mut command: Command) -> Result<(), String> {
   let begun: io::Result<_> = command.spawn();
   begun.map_err(|err| format!("{}: {err}", launcher.display()))?;
   process::exit(0);
}

#[cfg(windows)]
fn once_we_are_gone(launcher: &Path) -> Command {
   let mut command = Command::new(launcher);
   command.arg("--wait-pid").arg(process::id().to_string());
   command
}

#[cfg(unix)]
fn once_we_are_gone(launcher: &Path) -> Command {
   use std::os::unix::process::CommandExt as _;

   const WAIT: &str =
      r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; shift; exec "$@""#;

   let opener: &[&str] = if cfg!(target_os = "macos") {
      &["/usr/bin/open", "-n", "-a"]
   } else {
      &[]
   };
   let mut command = shell();
   command
      .args(["-c", WAIT, "restart"])
      .arg(process::id().to_string())
      .args(opener)
      .arg(launcher)
      .process_group(0);
   command
}

#[cfg(unix)]
pub fn shell() -> Command {
   use std::process::Stdio;

   let mut shell = Command::new("/bin/sh");
   shell
      .env_remove("LD_PRELOAD")
      .env_remove("DYLD_INSERT_LIBRARIES")
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null());
   shell
}
