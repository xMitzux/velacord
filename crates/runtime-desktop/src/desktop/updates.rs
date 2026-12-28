use std::{
   sync::Mutex,
   thread,
   time::Duration,
};

use phoenix_runtime::{
   Notice,
   update::{
      self,
      Slot,
      Update,
   },
};

use crate::{
   managed,
   recovery,
   switches::locked,
};

const READ_THE_MESSAGE: Duration = Duration::from_secs(2);
const LOOK_AT_THE_CALL: Duration = Duration::from_secs(5);

struct Installed {
   version: String,
   staged:  Option<Update>,
}

static INSTALLED: Mutex<Option<Installed>> = Mutex::new(None);

impl Installed {
   fn covers(&self, update: &Update) -> bool {
      let Some(staged) = &self.staged else {
         return false;
      };
      let mut plugins = update.plugin_crcs.iter();
      staged.loader == update.loader
         && plugins.all(|(plugin, crc)| staged.plugin_crcs.get(plugin) == Some(crc))
   }
}

pub fn loader_is_installed(version: &str) -> bool {
   let installed = locked(&INSTALLED);
   installed
      .as_ref()
      .is_some_and(|installed| installed.version.as_str() >= version)
}

pub fn update_is_staged(update: &Update) -> bool {
   let installed = locked(&INSTALLED);
   installed
      .as_ref()
      .is_some_and(|installed| installed.covers(update))
}

fn remember_staged(update: Option<&Update>) {
   if let Some(installed) = locked(&INSTALLED).as_mut() {
      installed.staged = update.cloned();
   }
}

pub fn plugin_count<S: AsRef<str>>(names: &[S]) -> String {
   match names {
      [name] => format!("1 plugin: {}", name.as_ref()),
      [one, other] => format!("2 plugins: {}, {}", one.as_ref(), other.as_ref()),
      many => format!("{} plugins", many.len()),
   }
}

pub fn restart_after_update() {
   if let Some(slot) = update::begin("Restarting Velacord...") {
      thread::spawn(move || {
         if let Err(err) = recovery::restart() {
            log::warn!("restart after update: {err}");
            report(
               slot,
               "Couldn't restart Discord. Close it and open it again.".to_owned(),
            );
         }
      });
   }
}

fn report(slot: Slot, text: String) {
   phoenix_ui_desktop::toast(&text);
   slot.finish(Some(text));
}

pub fn run(slot: Slot, version: &str, update: &Update) {
   let installed = install(&slot, version, update);
   let restarts = cfg!(windows) && installed.is_ok() && update_is_staged(update);
   let text = match installed {
      Ok(_) if restarts && in_call() => {
         format!("Updated to Velacord {version}. Discord restarts when your call ends.")
      },
      Ok(_) if restarts => format!("Updated to Velacord {version}. Restarting Discord..."),
      Ok(text) => text,
      Err(err) => {
         log::error!("loader update: {err}");
         "Couldn't update Velacord. Try again later.".to_owned()
      },
   };
   report(slot, text);
   if restarts {
      thread::spawn(restart_outside_calls);
   }
}

fn restart_outside_calls() {
   thread::sleep(READ_THE_MESSAGE);
   while in_call() {
      thread::sleep(LOOK_AT_THE_CALL);
   }
   restart_after_update();
}

fn in_call() -> bool {
   #[cfg(windows)]
   return crate::call_check::in_call();
   #[cfg(not(windows))]
   false
}

fn install(slot: &Slot, version: &str, update: &Update) -> Result<String, String> {
   let ready = format!("Updated to Velacord {version}. Restart Velacord to apply.");
   if update_is_staged(update) {
      return Ok(ready);
   }
   if !loader_is_installed(version) {
      #[cfg(any(windows, target_os = "linux"))]
      crate::discord_update::stage_for_loader(&|step| slot.step(step))?;
      slot.step(format!("Downloading Velacord {version}..."));
      recovery::install_loader(version, update)?;
      *locked(&INSTALLED) = Some(Installed {
         version: version.to_owned(),
         staged:  None,
      });
   }

   slot.step("Staging plugin updates...");
   remember_staged(None);
   let failed = update::stage_plugins(version, update);
   if failed.is_empty() {
      remember_staged(Some(update));
      return Ok(ready);
   }
   Ok(format!(
      "Updated loader to Velacord {version}, but failed to stage {} plugin(s) ({}). Restart \
       Velacord to apply.",
      failed.len(),
      failed.join("; ")
   ))
}

pub fn announce(notice: &Notice<'_>) {
   match notice {
      Notice::PluginsUpdated([]) => {},
      Notice::PluginsUpdated(names) => {
         let body = format!("Reloaded {}", plugin_count(names));
         phoenix_ui_desktop::notify("Plugins updated", Some(&body));
      },
      Notice::UpdateAvailable(update) => {
         phoenix_ui_desktop::notify("Velacord update available", Some(&available(update)));
      },
   }
}

fn available(update: &Update) -> String {
   let mut parts: Vec<String> = update
      .loader
      .as_deref()
      .map(loader_part)
      .into_iter()
      .collect();
   if !update.plugins.is_empty() {
      parts.push(plugin_count(&update.plugins));
   }
   if parts.is_empty() {
      return "Open Settings -> Velacord".to_owned();
   }
   parts.join(" · ")
}

fn loader_part(version: &str) -> String {
   let hint = if loader_is_installed(version) {
      "restart to apply"
   } else if let Some(why) = managed::kept(version) {
      return format!("Velacord {version} did not apply: {}", why.describe());
   } else if recovery::installs_loader() {
      "apply in Velacord Settings"
   } else {
      "restart to update"
   };
   format!("Velacord {version} ({hint})")
}

#[cfg(test)]
mod tests {
   use super::*;

   fn update(loader: &str, plugins: &[(&str, u32)]) -> Update {
      let mut update = Update {
         loader: Some(loader.to_owned()),
         ..Update::default()
      };
      for (name, crc) in plugins {
         update.plugin_crcs.insert((*name).to_owned(), *crc);
      }
      update
   }

   #[test]
   fn plugins_are_named_until_there_are_too_many() {
      assert_eq!(plugin_count(&["one"]), "1 plugin: one");
      assert_eq!(plugin_count(&["one", "two"]), "2 plugins: one, two");
      assert_eq!(plugin_count(&["one", "two", "three"]), "3 plugins");
      assert_eq!(plugin_count::<&str>(&[]), "0 plugins");
   }

   #[test]
   fn a_staged_update_covers_the_same_or_fewer_plugins() {
      let installed = Installed {
         version: "2".to_owned(),
         staged:  Some(update("2", &[("a", 1), ("b", 2)])),
      };
      assert!(installed.covers(&update("2", &[("a", 1), ("b", 2)])));
      assert!(installed.covers(&update("2", &[("b", 2)])));
      assert!(!installed.covers(&update("2", &[("b", 3)])));
      assert!(!installed.covers(&update("2", &[("c", 1)])));
      assert!(!installed.covers(&update("3", &[("a", 1)])));
      let none = Installed {
         version: "2".to_owned(),
         staged:  None,
      };
      assert!(!none.covers(&update("2", &[])));
   }
}
