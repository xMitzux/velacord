use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   io,
   path::Path,
   sync::Mutex,
};

use serde::{
   Deserialize,
   Serialize,
};

use crate::{
   Chosen,
   Error,
   io_error,
   shared::held,
   wasm,
   whole_file,
};

type Settings = BTreeMap<String, BTreeMap<String, Chosen>>;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Choices {
   disabled:                BTreeSet<String>,
   enabled:                 BTreeSet<String>,
   settings:                Settings,
   pub(crate) staff:        bool,
   pub(crate) remote_shell: bool,
}

static SETTINGS: Mutex<Settings> = Mutex::new(Settings::new());

fn read(path: &Path) -> Result<Choices, Error> {
   let saved = whole_file::load_json(path).map_err(io_error(path))?;
   Ok(saved.unwrap_or_else(|error| {
      log::error!("{}: {error}", path.display());
      Choices::default()
   }))
}

pub(crate) fn load(path: &Path) -> Result<Choices, Error> {
   let mut saved = read(path)?;
   *held(&SETTINGS) = std::mem::take(&mut saved.settings);
   Ok(saved)
}

pub(crate) fn save() {
   let Some(state) = crate::state().filter(|_| !crate::safe_mode()) else {
      return;
   };
   let mut settings = held(&SETTINGS);
   let mut choices = Choices {
      staff: crate::is_staff_allowed(),
      remote_shell: crate::is_shell_allowed(),
      ..Choices::default()
   };
   if let Some(host) = wasm::host() {
      let (enabled, disabled) = host.toggled();
      choices.enabled.extend(enabled);
      choices.disabled.extend(disabled);
      settings.extend(host.chosen());
   }
   choices.settings.clone_from(&settings);
   let path = state.file_of_choices();
   if let Err(error) = write(&path, &choices) {
      log::error!("{}: {error}", path.display());
   }
}

pub(crate) fn forget_switch(path: &Path, name: &str) -> Result<(), Error> {
   let mut choices = read(path)?;
   let was_on = choices.enabled.remove(name);
   if choices.disabled.remove(name) || was_on {
      write(path, &choices).map_err(io_error(path))?;
   }
   Ok(())
}

fn write(path: &Path, choices: &Choices) -> io::Result<()> {
   whole_file::write_only_changes(path, &serde_json::to_vec(choices)?)
}

#[cfg(test)]
mod tests {
   use std::fs;

   use super::*;

   #[test]
   fn choices_are_read_back_as_they_were_saved() {
      let path = std::env::temp_dir().join(format!("velacord-saved-{}.json", std::process::id()));
      assert!(!read(&path).unwrap().staff);
      let text = r#"{"disabled":["b"],"enabled":["c"],"settings":{"gone":{"size":3.0}},"staff":true,"remote_shell":false}"#;
      write(&path, &serde_json::from_str(text).unwrap()).unwrap();
      let saved = read(&path).unwrap();
      let written = fs::read_to_string(&path).unwrap();
      for name in ["b", "c", "gone"] {
         forget_switch(&path, name).unwrap();
      }
      let forgotten = read(&path).unwrap();
      fs::write(&path, "{broken").unwrap();
      let broken = read(&path).unwrap();
      fs::remove_file(&path).unwrap();
      assert!(saved.staff && !saved.remote_shell && saved.settings.contains_key("gone"));
      assert_eq!(written, text);
      assert!(forgotten.enabled.is_empty() && forgotten.disabled.is_empty());
      assert!(forgotten.staff && forgotten.settings.contains_key("gone"));
      assert!(broken.settings.is_empty() && !broken.staff);
   }
}
