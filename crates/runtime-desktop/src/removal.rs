use std::{
   path::Path,
   process::Command,
};

use phoenix_runtime::ChoiceSpec;

use crate::managed::Loader;

const TITLE: &str = "Uninstall Velacord?";

pub fn ask() {
   let Some(platform) = phoenix_runtime::platform() else {
      return;
   };
   if let Loader::Development(_) = crate::managed::loader() {
      phoenix_ui_desktop::toast("This is a development build. There is nothing to uninstall.");
      return;
   }
   let picked = platform.choose(
      Some(TITLE),
      Some(
         "Discord closes and Velacord is removed from this computer. A call you are in ends.\n\n\
          Discord itself and your login stay. Your settings are your plugin choices, themes and \
          everything plugins saved.",
      ),
      &[
         ChoiceSpec::new("Uninstall and delete my settings", true),
         ChoiceSpec::new("Uninstall, keep my settings", true),
         ChoiceSpec::new("Cancel", false),
      ],
   );
   let delete_settings = match picked {
      Ok(Some(0)) => true,
      Ok(Some(1)) => false,
      Ok(_) => return,
      Err(err) => {
         log::warn!("uninstall: ask: {err:?}");
         phoenix_ui_desktop::toast("Couldn't open the uninstall question. Try again.");
         return;
      },
   };
   let settings = delete_settings
      .then(phoenix_runtime::state)
      .flatten()
      .map(|state| state.home.clone());
   if delete_settings && settings.is_none() {
      log::warn!("uninstall: the settings folder is unknown");
      phoenix_ui_desktop::toast("Couldn't find your Velacord settings. Nothing was uninstalled.");
      return;
   }
   match start(settings.as_deref()) {
      Ok(()) => {
         log::info!("uninstall: started, closing Discord");
         std::process::exit(0);
      },
      Err(err) => {
         log::warn!("uninstall: {err}");
         phoenix_ui_desktop::toast("Couldn't start the uninstaller. Nothing was changed.");
      },
   }
}

#[cfg(windows)]
fn start(settings: Option<&Path>) -> Result<(), String> {
   let launcher = crate::managed::managed()
      .map(|loader| loader.with_file_name("velacord.exe"))
      .filter(|launcher| launcher.is_file())
      .ok_or("the Velacord launcher is not installed")?;
   let mut command = Command::new(&launcher);
   command
      .arg("--wait-pid")
      .arg(std::process::id().to_string())
      .arg("--uninstall");
   if let Some(settings) = settings {
      command.arg("--delete-settings").arg(settings);
   }
   command
      .spawn()
      .map(drop)
      .map_err(|err| format!("{}: {err}", launcher.display()))
}

#[cfg(unix)]
fn start(settings: Option<&Path>) -> Result<(), String> {
   use std::{
      os::unix::process::CommandExt as _,
      process::Stdio,
   };

   #[cfg(target_os = "macos")]
   const INSTALLER: &str = include_str!("../../../scripts/velacord-macos.sh");
   #[cfg(not(target_os = "macos"))]
   const INSTALLER: &str = include_str!("../../../scripts/velacord-linux.sh");
   const REMOVE: &str = r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done
/bin/sh -c "$2" velacord --uninstall
[ -z "$3" ] || rm -rf "$3""#;

   Command::new("/bin/sh")
      .args(["-c", REMOVE, "_"])
      .arg(std::process::id().to_string())
      .arg(INSTALLER)
      .arg(settings.unwrap_or_else(|| Path::new("")))
      .env_remove("LD_PRELOAD")
      .env_remove("DYLD_INSERT_LIBRARIES")
      .current_dir("/")
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .process_group(0)
      .spawn()
      .map(drop)
      .map_err(|err| err.to_string())
}
