use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   io::ErrorKind,
   path::Path,
};

use super::WasmError;
use crate::Chosen;

#[derive(Default)]
pub struct Choices {
   pub(crate) enabled: Option<bool>,
   pub(super) chosen:  BTreeMap<String, Chosen>,
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
pub(super) struct Saved {
   enabled:  BTreeSet<String>,
   disabled: BTreeSet<String>,
   settings: BTreeMap<String, BTreeMap<String, Chosen>>,
}

impl Saved {
   pub(super) fn read(path: &Path) -> Result<Self, String> {
      let bytes = match std::fs::read(path) {
         Ok(bytes) => bytes,
         Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Self::default()),
         Err(err) => return Err(format!("{}: {err}", path.display())),
      };
      let saved = serde_json::from_slice(&bytes).inspect_err(|err| {
         let path = path.display();
         log::warn!("wasm: {path} does not parse, plugins get their defaults: {err}");
      });
      Ok(saved.unwrap_or_default())
   }

   pub(super) fn enabled(&self, name: &str) -> Option<bool> {
      let on = self.enabled.contains(name);
      let off = self.disabled.contains(name);
      (on || off).then_some(!off)
   }

   pub(super) fn take(&mut self, name: &str) -> Choices {
      let enabled = if crate::safe_mode() {
         Some(false)
      } else {
         self.enabled(name)
      };
      Choices {
         enabled,
         chosen: self.settings.remove(name).unwrap_or_default(),
      }
   }
}

pub fn choices(path: &Path, name: &str) -> Result<Choices, WasmError> {
   let mut saved = Saved::read(path).map_err(|why| WasmError::start(name, why))?;
   Ok(saved.take(name))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn choices_are_read_per_plugin() {
      let path = std::env::temp_dir().join(format!("velacord-choices-{}.json", std::process::id()));
      let text = r#"{"enabled":["a","c"],"disabled":["b","c"],"settings":{"a":{"size":3.0}}}"#;
      std::fs::write(&path, text).unwrap();
      let saved = Saved::read(&path).unwrap();
      let on = ["a", "b", "c", "d"].map(|name| saved.enabled(name));
      assert_eq!(on, [Some(true), Some(false), Some(false), None]);
      let choices = choices(&path, "a").unwrap();
      assert!(matches!(choices.chosen.get("size"), Some(Chosen::Number(size)) if *size == 3.0));
      std::fs::write(&path, "{broken").unwrap();
      assert_eq!(Saved::read(&path).unwrap().enabled("a"), None);
      std::fs::remove_file(&path).unwrap();
      assert!(Saved::read(&path).unwrap().settings.is_empty());
   }
}
