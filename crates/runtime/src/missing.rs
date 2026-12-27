use std::{
   collections::BTreeSet,
   path::Path,
   time::Duration,
};

use crate::ChoiceSpec;

const DECLINED: &str = "missing-plugins-declined.json";

const SETTLE: Duration = Duration::from_secs(20);

pub fn offer() {
   std::thread::spawn(|| {
      std::thread::sleep(SETTLE);
      if let Err(err) = ask() {
         log::info!("missing plugins: {err}");
      }
   });
}

fn ask() -> Result<(), String> {
   let state = crate::state().ok_or("Velacord has not started")?;
   let loaded: BTreeSet<String> = crate::plugins()
      .into_iter()
      .map(|plugin| plugin.name)
      .collect();
   let declined = names(&state.home.join(DECLINED), None);
   let candidates = names(&state.choices_path(), Some("enabled"));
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
   let shown = missing
      .iter()
      .map(|name| crate::display::display_name(name))
      .collect::<Vec<_>>()
      .join(", ");
   let picked = platform
      .choose(
         Some("Some of your plugins didn't load"),
         Some(&format!(
            "These plugins are turned on, but Velacord couldn't load them: {shown}.\n\nIt can \
             install them again from the plugin catalog. Your settings and saved data are still \
             there."
         )),
         &[
            ChoiceSpec::new("Install them again", false),
            ChoiceSpec::new("Leave them out", false),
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
      if let Err(err) = crate::update::install_listed(name) {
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
