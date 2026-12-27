use std::path::PathBuf;

use crate::{
   Error,
   system,
};

const WEB: [&str; 3] = ["https://", "http://", "discord://"];

pub struct Pick {
   pub title:      &'static str,
   pub label:      &'static str,
   pub extensions: &'static [&'static str],
}

impl Pick {
   pub const ANY: Self = Self::new("Choose a File for the Command", "All Files", &[]);
   pub const DESIGN: Self = Self::new("Open a Velacord Design", "Velacord Designs", &["velatheme"]);
   pub const PICTURE: Self = Self::new("Choose a Background Picture", "Pictures", &[
      "png", "jpg", "jpeg", "webp",
   ]);
   pub const PLUGIN: Self = Self::new("Install Velacord Plugin (.wasm)", "Velacord Plugins", &[
      "wasm",
   ]);
   pub const SAVE_DESIGN: Self = Self::new(
      "Save Your Design",
      Self::DESIGN.label,
      Self::DESIGN.extensions,
   );
   pub const THEME: Self = Self::new("Import Velacord Theme (.css, .json)", "Themes", &[
      "css", "json",
   ]);

   const fn new(
      title: &'static str,
      label: &'static str,
      extensions: &'static [&'static str],
   ) -> Self {
      Self {
         title,
         label,
         extensions,
      }
   }

   #[cfg(any(windows, target_os = "linux", test))]
   pub(crate) fn patterns(&self, between: &str) -> String {
      match self.extensions {
         [] => "*".to_owned(),
         some => {
            some
               .iter()
               .map(|ending| format!("*.{ending}"))
               .collect::<Vec<_>>()
               .join(between)
         },
      }
   }
}

#[must_use]
pub fn pick_path(pick: &Pick) -> Option<PathBuf> {
   system::pick(pick, None)
}

#[must_use]
pub fn save_path(pick: &Pick, name: &str) -> Option<PathBuf> {
   system::pick(pick, Some(name))
}

#[must_use]
pub fn pick_plugin_file() -> Option<(String, Vec<u8>)> {
   let path = pick_path(&Pick::PLUGIN)?;
   let name = path.file_name()?.to_string_lossy().into_owned();
   match std::fs::read(&path) {
      Ok(bytes) => Some((name, bytes)),
      Err(err) => {
         log::warn!("plugin file: could not read {name}: {err}");
         None
      },
   }
}

pub fn open_url(url: &str) -> Result<(), Error> {
   if WEB.iter().any(|start| url.starts_with(start)) {
      system::open(url)
   } else {
      Err(Error::new(format!("refusing to open non-web URL: {url}")))
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Pick,
      open_url,
   };

   #[test]
   fn only_web_and_discord_links_are_opened() {
      for url in [
         "file:///C:/Windows/notepad.exe",
         "javascript:alert(1)",
         "calc.exe",
         "",
      ] {
         assert!(open_url(url).is_err(), "{url}");
      }
   }

   #[test]
   fn patterns_name_every_ending() {
      assert_eq!(Pick::THEME.patterns(";"), "*.css;*.json");
      assert_eq!(Pick::PICTURE.patterns(" "), "*.png *.jpg *.jpeg *.webp");
      assert_eq!(Pick::SAVE_DESIGN.patterns(";"), "*.velatheme");
      assert_eq!(Pick::ANY.patterns(";"), "*");
   }
}
