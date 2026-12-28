use std::{
   fs,
   path::Path,
   process::Command,
};

use phoenix_themes::{
   InstalledTheme,
   list_themes,
};

use crate::mana_theme;

mod geometry;
mod radius;
mod windows;

pub use mana_theme::{
   is_supported,
   set_css,
};
pub use radius::{
   draw_hooked,
   install,
};
pub use windows::card_mark;

pub fn clear() {
   mana_theme::forget_saved();
   mana_theme::restore_persisted();
}

pub struct ThemeFile {
   pub file:        String,
   pub name:        String,
   pub description: Option<String>,
   pub author:      Option<String>,
   pub settings:    bool,
}

impl From<InstalledTheme> for ThemeFile {
   fn from(InstalledTheme { file, meta }: InstalledTheme) -> Self {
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
pub fn list(dir: &Path) -> Vec<ThemeFile> {
   list_themes(dir).into_iter().map(ThemeFile::from).collect()
}

pub fn open_dir(dir: &Path) {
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
      ThemeMeta,
      params::{
         Param,
         ParamKind,
      },
   };

   use super::*;

   #[test]
   fn a_theme_tells_whether_it_has_settings() {
      let theme = |params| {
         ThemeFile::from(InstalledTheme {
            file: "a.theme.css".to_owned(),
            meta: ThemeMeta {
               name: "A".to_owned(),
               author: Some("B".to_owned()),
               params,
               ..ThemeMeta::default()
            },
         })
      };
      let plain = theme(Vec::new());
      assert_eq!(
         (plain.name.as_str(), plain.author.as_deref()),
         ("A", Some("B"))
      );
      assert!(!plain.settings);
      let speed = Param {
         name:  "speed".to_owned(),
         label: "Speed".to_owned(),
         kind:  ParamKind::Number {
            default: 1.0,
            min:     None,
            max:     None,
         },
      };
      assert!(theme(vec![speed]).settings);
   }
}
