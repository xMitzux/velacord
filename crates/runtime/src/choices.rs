use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   fs,
   io::{
      self,
      ErrorKind,
   },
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
   atomic_file,
   io_error,
   shared::held,
   wasm,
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
   let saved = match fs::read(path) {
      Ok(saved) => saved,
      Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Choices::default()),
      Err(error) => return Err(io_error(path)(error)),
   };
   Ok(serde_json::from_slice(&saved).unwrap_or_else(|error| {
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
      staff: crate::staff_enabled(),
      remote_shell: crate::remote_shell_enabled(),
      ..Choices::default()
   };
   if let Some(host) = wasm::host() {
      let (enabled, disabled) = host.toggled();
      choices.enabled.extend(enabled);
      choices.disabled.extend(disabled);
      settings.extend(host.chosen());
   }
   choices.settings.clone_from(&settings);
   let path = state.choices_path();
   if let Err(error) = write(&path, &choices) {
      log::error!("{}: {error}", path.display());
   }
}

fn write(path: &Path, choices: &Choices) -> io::Result<()> {
   atomic_file::write_if_changed(path, &serde_json::to_vec(choices)?)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn choices_are_read_back_as_they_were_saved() {
      let path = std::env::temp_dir().join(format!("velacord-saved-{}.json", std::process::id()));
      assert!(!read(&path).unwrap().staff);
      let text = r#"{"disabled":["b"],"enabled":["c"],"settings":{"gone":{"size":3.0}},"staff":true,"remote_shell":false}"#;
      write(&path, &serde_json::from_str(text).unwrap()).unwrap();
      let saved = read(&path).unwrap();
      let written = fs::read_to_string(&path).unwrap();
      fs::write(&path, "{broken").unwrap();
      let broken = read(&path).unwrap();
      fs::remove_file(&path).unwrap();
      assert!(saved.staff && !saved.remote_shell && saved.settings.contains_key("gone"));
      assert_eq!(written, text);
      assert!(broken.settings.is_empty() && !broken.staff);
   }
}
