use std::path::{
   Path,
   PathBuf,
};

use phoenix_hook::image::Image;

mod geometry;
mod radius;
mod windows;

pub use windows::card_mark;

pub fn draw_hooked() -> bool {
   radius::DRAW_HOOKED.load(std::sync::atomic::Ordering::Acquire)
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   radius::install(image, ix);
}

#[must_use]
pub fn is_supported() -> bool {
   crate::mana_theme::is_supported()
}

pub fn set_css(css: &str) -> bool {
   crate::mana_theme::set_css(css)
}

pub fn clear() {
   crate::mana_theme::forget_saved();
   crate::mana_theme::restore_persisted();
}

pub struct ThemeFile {
   pub file:        String,
   pub name:        String,
   pub description: Option<String>,
   pub author:      Option<String>,
   pub settings:    bool,
}

#[must_use]
pub fn list(dir: &Path) -> Vec<ThemeFile> {
   phoenix_themes::list_themes(dir)
      .into_iter()
      .map(|entry| {
         ThemeFile {
            file:        entry.file,
            name:        entry.meta.name,
            description: entry.meta.description,
            author:      entry.meta.author,
            settings:    !entry.meta.params.is_empty(),
         }
      })
      .collect()
}

pub fn open_dir(dir: &Path) {
   let _ = std::fs::create_dir_all(dir);
   let opener = if cfg!(windows) {
      "explorer"
   } else if cfg!(target_os = "macos") {
      "open"
   } else {
      "xdg-open"
   };
   let _ = std::process::Command::new(opener)
      .arg(PathBuf::from(dir))
      .status();
}
