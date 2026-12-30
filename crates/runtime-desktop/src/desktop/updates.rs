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
      let mut plugins = update.plugin_sums.iter();
      staged.loader == update.loader
         && plugins.all(|(plugin, crc)| staged.plugin_sums.get(plugin) == Some(crc))
   }
}

pub fn has_newest_loader(version: &str) -> bool {
   let installed = locked(&INSTALLED);
   installed
      .as_ref()
      .is_some_and(|installed| installed.version.as_str() >= version)
}

pub fn waits_for_restart(update: &Update) -> bool {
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

pub fn restart_for_update() {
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
   let restarts = cfg!(windows) && installed.is_ok() && waits_for_restart(update);
   let text = match installed {
      Ok(_) if restarts && is_calling() => {
         format!("Updated to Velacord {version}. Discord restarts when your call ends.")
      },
      Ok(_) if restarts => format!("Updated to Velacord {version}. Restarting Discord..."),
      Ok(text) => text,
      Err(err) => {
         log::error!("trouble with the Velacord update: {err}");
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
   while is_calling() {
      thread::sleep(LOOK_AT_THE_CALL);
   }
   restart_for_update();
}

fn is_calling() -> bool {
   #[cfg(windows)]
   return crate::call_check::is_calling();
   #[cfg(not(windows))]
   false
}

fn install(slot: &Slot, version: &str, update: &Update) -> Result<String, String> {
   let ready = format!("Restart Discord to get Velacord {version}.");
   if waits_for_restart(update) {
      return Ok(ready);
   }
   if !has_newest_loader(version) {
      #[cfg(any(windows, target_os = "linux"))]
      crate::own_discord::leave_for_loader(&|step| slot.step(step))?;
      slot.step(format!("Getting Velacord {version}..."));
      recovery::place_loader(version, update)?;
      *locked(&INSTALLED) = Some(Installed {
         version: version.to_owned(),
         staged:  None,
      });
   }

   slot.step("Getting plugin updates ready...");
   remember_staged(None);
   let failed = update::lay_plugins_ready(version, update);
   if failed.is_empty() {
      remember_staged(Some(update));
      return Ok(ready);
   }
   Ok(format!(
      "Velacord {version} is ready, but {} plugin(s) couldn't be prepared ({}). Restart Discord \
       to use it.",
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
         phoenix_ui_desktop::notify("New version of Velacord", Some(&available(update)));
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
      return "Velacord's settings have more".to_owned();
   }
   parts.join(" · ")
}

fn loader_part(version: &str) -> String {
   let hint = if has_newest_loader(version) {
      "needs a restart"
   } else if let Some(why) = managed::kept(version) {
      return format!(
         "Velacord {version} couldn't be put in place: {}",
         why.describe()
      );
   } else if recovery::does_place_loader() {
      "install it in Velacord's settings"
   } else {
      "a restart brings it"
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
         update.plugin_sums.insert((*name).to_owned(), *crc);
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
