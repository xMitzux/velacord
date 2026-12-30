use std::{
   path::PathBuf,
   sync::{
      Arc,
      OnceLock,
   },
};

use crate::{
   files,
   system,
};

type Run = Arc<dyn Fn() + Send + Sync>;

pub struct TrayPlan {
   pub devtools_url:       Arc<dyn Fn() -> String + Send + Sync>,
   pub folder_for_plugins: PathBuf,
   pub on_reload_all:      Option<Run>,
   pub on_check_updates:   Option<Run>,
   pub on_safe_restart:    Option<Run>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
   DevTools,
   Reload,
   Updates,
   CopyAddress,
   PluginFolder,
   SafeRestart,
}

pub const MENU: [Option<(Entry, &str)>; 9] = [
   Some((Entry::DevTools, "Open DevTools")),
   None,
   Some((Entry::Reload, "Load All Plugins Again")),
   Some((Entry::Updates, "Check for Updates")),
   None,
   Some((Entry::CopyAddress, "Copy the DevTools Address")),
   Some((Entry::PluginFolder, "Show the Plugins Folder")),
   None,
   Some((Entry::SafeRestart, "Restart With Plugins Off")),
];

static CONFIG: OnceLock<TrayPlan> = OnceLock::new();

pub fn put_in_tray(config: TrayPlan) {
   if CONFIG.set(config).is_ok() {
      system::put_in_tray();
   }
}

pub fn bring_up_devtools() {
   if let Some(config) = CONFIG.get() {
      let address = (config.devtools_url)();
      if let Err(err) = files::follow_link(&address) {
         log::warn!("devtools: could not open {address}: {err}");
      }
   }
}

pub fn choose(at: usize) {
   let (Some(&Some((entry, _))), Some(config)) = (MENU.get(at), CONFIG.get()) else {
      return;
   };
   let run = |run: &Option<Run>| {
      if let Some(run) = run {
         run();
      }
   };
   match entry {
      Entry::DevTools => bring_up_devtools(),
      Entry::Reload => run(&config.on_reload_all),
      Entry::Updates => run(&config.on_check_updates),
      Entry::CopyAddress => copy_address(config),
      Entry::PluginFolder => bring_up_folder(config),
      Entry::SafeRestart => {
         crate::run_beside("velacord-safe-restart", || run_safe_restart(config));
      },
   }
}

fn run_safe_restart(config: &TrayPlan) {
   if let Some(restart) = &config.on_safe_restart {
      restart();
   }
}

fn copy_address(config: &TrayPlan) {
   let address = (config.devtools_url)();
   match crate::copy(&address) {
      Ok(()) => system::notify("Velacord", &format!("Copied {address}")),
      Err(err) => log::warn!("tray: the DevTools address can't be copied: {err}"),
   }
}

fn bring_up_folder(config: &TrayPlan) {
   let folder = &config.folder_for_plugins;
   let opened = std::fs::create_dir_all(folder)
      .map_err(|err| crate::Error::new(err.to_string()))
      .and_then(|()| system::open(&folder.to_string_lossy()));
   if let Err(err) = opened {
      log::warn!("tray: the plugins folder can't be opened: {err}");
   }
}

#[cfg(test)]
mod tests {
   use super::MENU;

   #[test]
   fn every_menu_entry_is_there_once_with_a_name() {
      let entries = MENU.into_iter().flatten().collect::<Vec<_>>();
      assert_eq!(entries.len(), 6);
      for (at, (entry, label)) in entries.iter().enumerate() {
         assert!(!label.is_empty());
         assert!(
            entries[at + 1..]
               .iter()
               .all(|(other, name)| other != entry && name != label)
         );
      }
   }
}
