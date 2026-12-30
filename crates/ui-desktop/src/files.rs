use std::path::PathBuf;

use crate::{
   Error,
   system,
};

const WEB: [&str; 3] = ["https://", "http://", "discord://"];

pub struct Pick {
   pub title:    &'static str,
   pub label:    &'static str,
   pub suffixes: &'static [&'static str],
}

impl Pick {
   pub const ANY: Self = Self::new(
      "Which file do you want to send with the command?",
      "All Files",
      &[],
   );
   pub const DESIGN: Self = Self::new("Open a Velacord Design", "Velacord Designs", &["velatheme"]);
   pub const PICTURE: Self = Self::new("Choose a Background Picture", "Pictures", &[
      "png", "jpg", "jpeg", "webp",
   ]);
   pub const PLUGIN: Self = Self::new("Pick a plugin for Velacord (.wasm)", "Velacord Plugins", &[
      "wasm",
   ]);
   pub const SAVE_DESIGN: Self = Self::new(
      "Save Your Design",
      Self::DESIGN.label,
      Self::DESIGN.suffixes,
   );
   pub const THEME: Self = Self::new("Pick a theme for Velacord (.css, .json)", "Themes", &[
      "css", "json",
   ]);

   const fn new(
      title: &'static str,
      label: &'static str,
      suffixes: &'static [&'static str],
   ) -> Self {
      Self {
         title,
         label,
         suffixes,
      }
   }

   #[cfg(any(windows, target_os = "linux", test))]
   pub(crate) fn patterns(&self, between: &str) -> String {
      match self.suffixes {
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
pub fn choose_path(pick: &Pick) -> Option<PathBuf> {
   system::pick(pick, None)
}

#[must_use]
pub fn choose_target(pick: &Pick, name: &str) -> Option<PathBuf> {
   system::pick(pick, Some(name))
}

#[must_use]
pub fn choose_plugin_file() -> Option<(String, Vec<u8>)> {
   let path = choose_path(&Pick::PLUGIN)?;
   let name = path.file_name()?.to_string_lossy().into_owned();
   match std::fs::read(&path) {
      Ok(bytes) => Some((name, bytes)),
      Err(err) => {
         log::warn!("plugin file: could not read {name}: {err}");
         None
      },
   }
}

pub fn follow_link(url: &str) -> Result<(), Error> {
   if WEB.iter().any(|start| url.starts_with(start)) {
      system::open(url)
   } else {
      Err(Error::new(format!(
         "{url} doesn't lead to the web, so it isn't opened"
      )))
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Pick,
      follow_link,
   };

   #[test]
   fn only_web_and_discord_links_are_opened() {
      for url in [
         "file:///C:/Windows/notepad.exe",
         "javascript:alert(1)",
         "calc.exe",
         "",
      ] {
         assert!(follow_link(url).is_err(), "{url}");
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
