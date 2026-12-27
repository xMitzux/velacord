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

pub struct TrayConfig {
   pub devtools_url:     Arc<dyn Fn() -> String + Send + Sync>,
   pub plugins_dir:      PathBuf,
   pub on_reload_all:    Option<Run>,
   pub on_check_updates: Option<Run>,
   pub on_safe_restart:  Option<Run>,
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
   Some((Entry::Reload, "Reload All Plugins")),
   Some((Entry::Updates, "Check for Updates")),
   None,
   Some((Entry::CopyAddress, "Copy DevTools URL")),
   Some((Entry::PluginFolder, "Open Plugins Folder")),
   None,
   Some((Entry::SafeRestart, "Restart Without Plugins")),
];

static CONFIG: OnceLock<TrayConfig> = OnceLock::new();

pub fn start_tray(config: TrayConfig) {
   if CONFIG.set(config).is_ok() {
      system::start_tray();
   }
}

pub fn open_devtools() {
   if let Some(config) = CONFIG.get() {
      let address = (config.devtools_url)();
      if let Err(err) = files::open_url(&address) {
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
      Entry::DevTools => open_devtools(),
      Entry::Reload => run(&config.on_reload_all),
      Entry::Updates => run(&config.on_check_updates),
      Entry::CopyAddress => copy_address(config),
      Entry::PluginFolder => open_folder(config),
      Entry::SafeRestart => {
         crate::in_background("velacord-safe-restart", || run_safe_restart(config));
      },
   }
}

fn run_safe_restart(config: &TrayConfig) {
   if let Some(restart) = &config.on_safe_restart {
      restart();
   }
}

fn copy_address(config: &TrayConfig) {
   let address = (config.devtools_url)();
   match crate::copy(&address) {
      Ok(()) => system::notify("Velacord", &format!("Copied {address}")),
      Err(err) => log::warn!("tray: could not copy the DevTools address: {err}"),
   }
}

fn open_folder(config: &TrayConfig) {
   let folder = &config.plugins_dir;
   let opened = std::fs::create_dir_all(folder)
      .map_err(|err| crate::Error::new(err.to_string()))
      .and_then(|()| system::open(&folder.to_string_lossy()));
   if let Err(err) = opened {
      log::warn!("tray: could not open the plugins folder: {err}");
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
