use std::{
   fs,
   path::Path,
   process::Command,
};

use phoenix_themes::{
   ThemeEntry,
   installed_themes,
};

use crate::mana_theme;

mod geometry;
mod lists;
mod panes;
mod pictures;
mod radius;
mod windows;

pub use mana_theme::{
   is_supported,
   use_css,
};
pub use radius::install;
pub use windows::{
   card_mark,
   page_mark,
};

pub fn clear() {
   mana_theme::drop_saved();
   mana_theme::restore_choice();
}

pub struct ThemeCard {
   pub settings:    bool,
   pub file:        String,
   pub author:      Option<String>,
   pub name:        String,
   pub description: Option<String>,
}

impl From<ThemeEntry> for ThemeCard {
   fn from(ThemeEntry { file, meta }: ThemeEntry) -> Self {
      Self {
         file,
         settings: !meta.params.is_empty(),
         name: meta.name,
         description: meta.description,
         author: meta.author,
      }
   }
}

#[must_use]
pub fn list(dir: &Path) -> Vec<ThemeCard> {
   installed_themes(dir)
      .into_iter()
      .map(ThemeCard::from)
      .collect()
}

pub fn show_directory(dir: &Path) {
   const FILE_MANAGER: &str = if cfg!(windows) {
      "explorer"
   } else if cfg!(target_os = "macos") {
      "open"
   } else {
      "xdg-open"
   };
   let opened = fs::create_dir_all(dir).and_then(|()| Command::new(FILE_MANAGER).arg(dir).status());
   if let Err(err) = opened {
      log::warn!("opening {}: {err}", dir.display());
   }
}

#[cfg(test)]
mod tests {
   use phoenix_themes::{
      ThemeAbout,
      params::{
         Knob,
         KnobKind,
      },
   };

   use super::*;

   #[test]
   fn a_theme_tells_whether_it_has_settings() {
      let theme = |params| {
         ThemeCard::from(ThemeEntry {
            file: "a.theme.css".to_owned(),
            meta: ThemeAbout {
               name: "A".to_owned(),
               author: Some("B".to_owned()),
               params,
               ..ThemeAbout::default()
            },
         })
      };
      let plain = theme(Vec::new());
      assert_eq!(
         (plain.name.as_str(), plain.author.as_deref()),
         ("A", Some("B"))
      );
      assert!(!plain.settings);
      let speed = Knob {
         name:  "speed".to_owned(),
         label: "Speed".to_owned(),
         kind:  KnobKind::Number {
            default: 1.0,
            min:     None,
            max:     None,
         },
      };
      assert!(theme(vec![speed]).settings);
   }
}
