use std::{
   path::{
      Path,
      PathBuf,
   },
   sync::Mutex,
   thread,
};

use phoenix_runtime::{
   Arrangement,
   FolderRules,
   ScreenPiece,
   ServerBar,
};

use crate::{
   arrange,
   camera,
   emoji_style,
   layout,
   mana_theme,
   settings,
   switches::locked,
   window_font,
   window_theme,
};

#[derive(Clone, PartialEq, Eq)]
pub enum Owner {
   Wasm(u64),
   Settings,
}

struct Look {
   owner:  Mutex<Option<Owner>>,
   remove: fn(),
}

impl Look {
   const fn new(remove: fn()) -> Self {
      Self {
         owner: Mutex::new(None),
         remove,
      }
   }

   fn set(&self, owner: Owner, draw: impl FnOnce() -> bool) -> bool {
      let mut held = locked(&self.owner);
      let is_drawn = draw();
      *held = Some(owner);
      is_drawn
   }

   fn try_set(
      &self,
      owner: Owner,
      draw: impl FnOnce() -> Result<(), String>,
   ) -> Result<(), String> {
      let mut held = locked(&self.owner);
      draw()?;
      *held = Some(owner);
      drop(held);
      Ok(())
   }

   fn release(&self, owner: &Owner) {
      let mut held = locked(&self.owner);
      if held.take_if(|held| held == owner).is_some() {
         (self.remove)();
      }
   }
}

static CAMERA: Look = Look::new(|| {
   if let Err(err) = camera::show(None) {
      log::warn!("camera picture: {err}");
   }
});
static FOLDERS: Look = Look::new(|| {
   follow_folders(None);
});
static LAYOUT: Look = Look::new(|| {
   layout::set(&[]);
});
static SERVER_BAR: Look = Look::new(|| {
   arrange::set_server_bar(&ServerBar::default());
});
static ARRANGED: Look = Look::new(|| arrange::apply(&Arrangement::default()));
static FONTS: Look = Look::new(window_font::clear);
static EMOJI: Look = Look::new(emoji_style::clear);

pub fn set_camera(owner: Owner, file: &Path) -> Result<(), String> {
   CAMERA.try_set(owner, || camera::show(Some(file)))
}

pub fn set_folders(owner: Owner, rules: FolderRules) -> bool {
   FOLDERS.set(owner, || follow_folders(Some(rules)))
}

#[cfg(all(windows, x86_desktop))]
use crate::folders::set as follow_folders;

#[cfg(not(all(windows, x86_desktop)))]
const fn follow_folders(_: Option<FolderRules>) -> bool {
   false
}

pub fn set_layout(owner: Owner, pieces: &[ScreenPiece]) -> bool {
   LAYOUT.set(owner, || layout::set(pieces))
}

pub fn set_server_bar(owner: Owner, bar: &ServerBar) -> bool {
   SERVER_BAR.set(owner, || arrange::set_server_bar(bar))
}

pub fn arrange(owner: Owner, arrangement: &Arrangement) {
   ARRANGED.set(owner, || {
      arrange::apply(arrangement);
      true
   });
}

pub fn wear_fonts(owner: Owner, main: &str, mono: &str) {
   FONTS.set(owner, || {
      window_font::set(main, mono);
      true
   });
}

pub fn set_emoji(owner: Owner, folder: &Path) -> Result<(), String> {
   EMOJI.try_set(owner, || emoji_style::set(folder))
}

pub fn release(owner: &Owner) {
   for look in [&CAMERA, &FOLDERS, &LAYOUT, &SERVER_BAR, &ARRANGED] {
      look.release(owner);
   }
   let theme = locked(&THEME);
   let has_theme = theme.as_ref().is_some_and(|theme| theme.is_from(owner));
   drop(theme);
   if has_theme {
      forget_theme();
   }
   FONTS.release(owner);
   EMOJI.release(owner);
}

struct Theme {
   owner: Owner,
   file:  Option<String>,
}

impl Theme {
   fn is_from(&self, owner: &Owner) -> bool {
      self.owner == *owner
   }
}

static THEME: Mutex<Option<Theme>> = Mutex::new(None);

pub fn theme_folder() -> PathBuf {
   const FOLDER: &str = "themes";
   let Some(state) = phoenix_runtime::state() else {
      return FOLDER.into();
   };
   state.folder_for_plugins().with_file_name(FOLDER)
}

fn wear(owner: Owner, file: Option<&str>) {
   let file = file.map(str::to_owned);
   *locked(&THEME) = Some(Theme { owner, file });
}

pub fn use_file(owner: Owner, file: &str) -> Result<(), String> {
   if mana_theme::is_supported() {
      mana_theme::use_file(&theme_folder(), file).map(|_| wear(owner, Some(file)))
   } else {
      Err("this Discord can't take themes".into())
   }
}

pub fn use_css(owner: Owner, css: &str) -> bool {
   wear(owner, None);
   mana_theme::drop_saved();
   window_theme::use_css(css)
}

pub fn forget_theme() {
   *locked(&THEME) = None;
   window_theme::clear();
}

pub fn file_in_use() -> Option<String> {
   locked(&THEME)
      .as_ref()
      .map_or_else(mana_theme::file_in_use, |theme| theme.file.clone())
}

pub fn lists_themes() -> bool {
   mana_theme::shows_saved()
}

fn shows_themes(plugin: &str) -> bool {
   matches!(plugin, "desktop-themes" | "shader-background")
}

const fn hides_saved(theme: &Theme) -> bool {
   matches!(theme.owner, Owner::Wasm(_))
}

pub fn watch_theme_plugins() {
   let plugins = phoenix_runtime::plugins();
   let mut on = plugins.iter().filter(|plugin| plugin.state.is_on());
   let is_themed = on.any(|plugin| shows_themes(&plugin.name));
   if !mana_theme::reload_choice(is_themed) {
      return;
   }
   let what = if is_themed { "a" } else { "no" };
   log::info!("themes: a {what} theme plugin is running");
   let mut theme = locked(&THEME);
   let is_hidden = theme.as_ref().is_some_and(hides_saved);
   if !is_hidden {
      *theme = None;
   }
   drop(theme);
   match (is_hidden, is_themed) {
      (true, _) => {},
      (false, true) => {
         thread::spawn(mana_theme::restore_choice);
      },
      (false, false) => mana_theme::restore_choice(),
   }
   settings::refresh();
}

#[cfg(test)]
mod tests {
   use std::sync::atomic::{
      AtomicUsize,
      Ordering,
   };

   use super::*;

   #[test]
   fn only_two_plugins_show_themes() {
      let plugins = [
         "desktop-themes",
         "font-changer",
         "shader-background",
         "theme-studio",
      ];
      assert_eq!(plugins.map(shows_themes), [true, false, true, false]);
   }

   #[test]
   fn a_saved_theme_waits_behind_a_plugin_look() {
      let hides = |owner| hides_saved(&Theme { owner, file: None });
      assert!(hides(Owner::Wasm(3)));
      assert!(!hides(Owner::Settings));
   }

   #[test]
   fn a_theme_belongs_to_who_set_it() {
      let theme = Theme {
         owner: Owner::Wasm(3),
         file:  None,
      };
      assert!(theme.is_from(&Owner::Wasm(3)));
      assert!(!theme.is_from(&Owner::Wasm(4)) && !theme.is_from(&Owner::Settings));
   }

   #[test]
   fn only_the_last_owner_takes_a_look_away() {
      static REMOVED: AtomicUsize = AtomicUsize::new(0);
      static LOOK: Look = Look::new(|| {
         REMOVED.fetch_add(1, Ordering::Relaxed);
      });
      let removed = |owner| {
         LOOK.release(&owner);
         REMOVED.load(Ordering::Relaxed)
      };
      assert!(LOOK.set(Owner::Wasm(1), || true));
      assert!(!LOOK.set(Owner::Wasm(2), || false));
      assert_eq!(removed(Owner::Wasm(1)), 0);
      assert_eq!(removed(Owner::Wasm(2)), 1);
      assert_eq!(removed(Owner::Wasm(2)), 1);
      assert!(LOOK.try_set(Owner::Settings, || Ok(())).is_ok());
      assert!(LOOK.try_set(Owner::Wasm(3), || Err("no".into())).is_err());
      assert_eq!(removed(Owner::Wasm(3)), 1);
      assert_eq!(removed(Owner::Settings), 2);
   }

   #[test]
   fn no_look_means_the_usual_width() {
      let usual = Arrangement::default();
      assert_eq!(usual.channels_width, 1.0);
      assert!(usual.surfaces.is_none() && usual.picture.is_none());
   }
}
