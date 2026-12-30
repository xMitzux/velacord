use std::{
   collections::BTreeSet,
   path::Path,
   time::Duration,
};

use crate::LookOfRow;

const DECLINED: &str = "missing-plugins-declined.json";

const SETTLE: Duration = Duration::from_secs(20);
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(1);
const LONGEST_UPDATE: u32 = 180;

pub fn offer() {
   std::thread::spawn(|| {
      std::thread::sleep(SETTLE);
      for _ in 0..LONGEST_UPDATE {
         if !crate::update::busy() {
            break;
         }
         std::thread::sleep(TRY_AGAIN_AFTER);
      }
      for look in [ask_for_outdated, ask] {
         if let Err(err) = look() {
            log::info!("missing plugins: {err}");
         }
      }
   });
}

fn ask_for_outdated() -> Result<(), String> {
   let mut outdated = crate::outdated();
   outdated.retain(|_, wanted| *wanted);
   if outdated.is_empty() || crate::update::test_build() {
      return Ok(());
   }
   let update = crate::update::look_and_wait().inspect_err(|_| {
      crate::toast(
         "Your plugins need their new version, but the update server can't be reached. Check your \
          connection.",
      );
   })?;
   let newer = update.map(|update| update.plugins).unwrap_or_default();
   let site = crate::update::Site::fetch()?;
   let (ready, unknown) = sort_out(outdated.into_keys(), &newer, |name| site.lists(name));
   let platform = crate::platform().ok_or("no platform")?;
   if !ready.is_empty() {
      log::info!("outdated plugins: {} have a new version", ready.join(", "));
      let message = format!(
         "Velacord has a new plugin system, and these plugins need their new version for it: \
          {}.\n\nYour settings and saved data are still there.",
         in_words(&ready)
      );
      let answers = [
         LookOfRow::new("Get them now", false),
         LookOfRow::new("Later", false),
      ];
      let picked = platform
         .choose(
            Some("Your plugins need an update"),
            Some(&message),
            &answers,
         )
         .map_err(|err| format!("couldn't ask: {err:?}"))?;
      if picked == Some(0) {
         crate::update::apply();
      }
   }
   if !unknown.is_empty() && crate::never_ran("outdated-plugins", &unknown.join("\n")) {
      log::info!(
         "outdated plugins: {} have no new version",
         unknown.join(", ")
      );
      let message = format!(
         "These plugins were made for an older Velacord and can't run anymore: {}.\n\nOnly the \
          person who made them can build a new version. Your settings are still there.",
         in_words(&unknown)
      );
      let answers = [LookOfRow::new("OK", false)];
      platform
         .choose(Some("Some plugins are too old"), Some(&message), &answers)
         .map_err(|err| format!("couldn't tell: {err:?}"))?;
   }
   Ok(())
}

fn sort_out(
   outdated: impl Iterator<Item = String>,
   newer: &[String],
   listed: impl Fn(&str) -> bool,
) -> (Vec<String>, Vec<String>) {
   let known = outdated.filter(|name| newer.contains(name) || !listed(name));
   known.partition(|name| newer.contains(name))
}

fn in_words(names: &[String]) -> String {
   let names = names.iter().map(|name| crate::display::display_name(name));
   names.collect::<Vec<_>>().join(", ")
}

fn ask() -> Result<(), String> {
   let state = crate::state().ok_or("Velacord isn't running yet")?;
   let loaded: BTreeSet<String> = crate::plugins()
      .into_iter()
      .map(|plugin| plugin.name)
      .chain(crate::outdated().into_keys())
      .collect();
   let declined = names(&state.home.join(DECLINED), None);
   let candidates = names(&state.file_of_choices(), Some("enabled"));
   let missing = gone(&candidates, &loaded, &declined);
   if missing.is_empty() {
      return Ok(());
   }
   let site = crate::update::Site::fetch()?;
   let missing: Vec<String> = missing
      .into_iter()
      .filter(|name| site.lists(name))
      .collect();
   if missing.is_empty() {
      return Ok(());
   }
   log::info!(
      "missing plugins: {} are on but not installed",
      missing.join(", ")
   );
   let platform = crate::platform().ok_or("no platform")?;
   let shown = in_words(&missing);
   let picked = platform
      .choose(
         Some("Some of your plugins didn't load"),
         Some(&format!(
            "These plugins are turned on, but Velacord couldn't load them: {shown}.\n\nIt can \
             install them again from the plugin catalog. Your settings and saved data are still \
             there."
         )),
         &[
            LookOfRow::new("Install them again", false),
            LookOfRow::new("Leave them out", false),
         ],
      )
      .map_err(|err| format!("couldn't ask: {err:?}"))?;
   match picked {
      Some(0) => install(&missing),
      Some(1) => remember_declined(&state.home.join(DECLINED), declined, &missing),
      _ => Ok(()),
   }
}

fn gone(candidates: &[String], loaded: &BTreeSet<String>, declined: &[String]) -> Vec<String> {
   candidates
      .iter()
      .filter(|name| !loaded.contains(*name) && !declined.contains(name))
      .cloned()
      .collect()
}

fn install(missing: &[String]) -> Result<(), String> {
   let mut failed = Vec::new();
   for name in missing {
      if let Err(err) = crate::update::install_by_name(name) {
         log::warn!("missing plugins: {name}: {err}");
         failed.push(crate::display::display_name(name));
      }
   }
   if failed.is_empty() {
      crate::toast("Your plugins are back");
   } else {
      crate::toast(&format!(
         "Couldn't install {} again. Try it in the plugin catalog.",
         failed.join(", ")
      ));
   }
   Ok(())
}

fn remember_declined(
   path: &Path,
   mut declined: Vec<String>,
   missing: &[String],
) -> Result<(), String> {
   for name in missing {
      if !declined.contains(name) {
         declined.push(name.clone());
      }
   }
   let text = serde_json::to_string(&declined).map_err(|err| err.to_string())?;
   std::fs::write(path, text).map_err(|err| format!("{}: {err}", path.display()))
}

fn names(path: &Path, key: Option<&str>) -> Vec<String> {
   let Ok(text) = std::fs::read_to_string(path) else {
      return Vec::new();
   };
   let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
      return Vec::new();
   };
   let list = match key {
      Some(key) => value.get(key).cloned().unwrap_or_default(),
      None => value,
   };
   list
      .as_array()
      .map(|items| {
         items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect()
      })
      .unwrap_or_default()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_plugins_that_are_on_but_not_loaded_and_not_declined_are_missing() {
      let candidates = ["calc".to_owned(), "notes".to_owned(), "spotify".to_owned()];
      let loaded = BTreeSet::from(["calc".to_owned()]);
      let declined = ["spotify".to_owned()];
      assert_eq!(gone(&candidates, &loaded, &declined), ["notes"]);
   }

   #[test]
   fn a_plugin_nobody_offers_is_told_apart_from_one_with_a_new_version() {
      let outdated = ["calc", "mine", "notes"].map(str::to_owned);
      let newer = ["calc".to_owned(), "spotify".to_owned()];
      let (ready, unknown) = sort_out(outdated.into_iter(), &newer, |name| name != "mine");
      assert_eq!(ready, ["calc"]);
      assert_eq!(unknown, ["mine"]);
   }

   #[test]
   fn the_enabled_list_and_the_declined_list_are_read() {
      let dir = std::env::temp_dir().join(format!("velacord-missing-{}", std::process::id()));
      std::fs::create_dir_all(&dir).unwrap();
      let choices = dir.join("plugins.json");
      std::fs::write(&choices, r#"{"enabled":["a","b"],"disabled":["c"]}"#).unwrap();
      assert_eq!(names(&choices, Some("enabled")), ["a", "b"]);
      let declined = dir.join(DECLINED);
      remember_declined(&declined, vec!["a".to_owned()], &[
         "b".to_owned(),
         "a".to_owned(),
      ])
      .unwrap();
      assert_eq!(names(&declined, None), ["a", "b"]);
      std::fs::remove_dir_all(dir).unwrap();
   }
}
