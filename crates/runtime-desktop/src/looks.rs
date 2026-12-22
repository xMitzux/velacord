use std::{
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      PoisonError,
   },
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
   gpui_font,
   gpui_theme,
   layout,
   mana_theme,
};

#[derive(Clone, PartialEq, Eq)]
pub enum Owner {
   Js(String),
   Wasm(u64),
   Settings,
}

struct Theme {
   owner: Owner,
   file:  Option<String>,
}

static THEME: Mutex<Option<Theme>> = Mutex::new(None);
static ARRANGED: Mutex<Option<Owner>> = Mutex::new(None);
static SERVER_BAR: Mutex<Option<Owner>> = Mutex::new(None);
static LAYOUT: Mutex<Option<Owner>> = Mutex::new(None);
static FOLDERS: Mutex<Option<Owner>> = Mutex::new(None);
static CAMERA: Mutex<Option<Owner>> = Mutex::new(None);
static FONTS: Mutex<Option<Owner>> = Mutex::new(None);
static EMOJI: Mutex<Option<Owner>> = Mutex::new(None);

pub fn themes_dir() -> PathBuf {
   phoenix_runtime::state().map_or_else(
      || PathBuf::from("themes"),
      |state| state.plugins_dir().with_file_name("themes"),
   )
}

pub fn apply_file(owner: Owner, file: &str) -> Result<(), String> {
   if !mana_theme::is_supported() {
      return Err("themes are not supported on this build".to_owned());
   }
   mana_theme::apply_file(&themes_dir(), file)?;
   *THEME.lock().unwrap_or_else(PoisonError::into_inner) = Some(Theme {
      owner,
      file: Some(file.to_owned()),
   });
   Ok(())
}

pub fn set_css(owner: Owner, css: &str) -> bool {
   *THEME.lock().unwrap_or_else(PoisonError::into_inner) = Some(Theme { owner, file: None });
   mana_theme::forget_saved();
   gpui_theme::set_css(css)
}

pub fn clear_theme() {
   *THEME.lock().unwrap_or_else(PoisonError::into_inner) = None;
   gpui_theme::clear();
}

pub fn active_file() -> Option<String> {
   THEME
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .map_or_else(mana_theme::active_file, |theme| theme.file.clone())
}

pub fn owns_file(owner: &Owner) -> bool {
   THEME
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .is_some_and(|theme| &theme.owner == owner && theme.file.is_some())
}

pub fn set_fonts(owner: Owner, main: &str, mono: &str) {
   gpui_font::set(main, mono);
   *FONTS.lock().unwrap_or_else(PoisonError::into_inner) = Some(owner);
}

pub fn clear_fonts() {
   *FONTS.lock().unwrap_or_else(PoisonError::into_inner) = None;
   gpui_font::clear();
}

pub fn set_emoji(owner: Owner, dir: &std::path::Path) -> Result<(), String> {
   let mut held = EMOJI.lock().unwrap_or_else(PoisonError::into_inner);
   crate::emoji_style::set(dir)?;
   *held = Some(owner);
   Ok(())
}

pub fn arrange(owner: Owner, arrangement: &Arrangement) {
   let mut arranged = ARRANGED.lock().unwrap_or_else(PoisonError::into_inner);
   *arranged = Some(owner);
   arrange::apply(arrangement);
}

pub fn set_server_bar(owner: Owner, bar: &ServerBar) -> bool {
   let mut held = SERVER_BAR.lock().unwrap_or_else(PoisonError::into_inner);
   let drawn = arrange::set_server_bar(bar);
   *held = Some(owner);
   drawn
}

pub fn set_folders(owner: Owner, rules: FolderRules) -> bool {
   let mut held = FOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
   let followed = follow_folders(Some(rules));
   *held = Some(owner);
   followed
}

#[cfg(all(windows, x86_desktop))]
fn follow_folders(rules: Option<FolderRules>) -> bool {
   crate::folders::set(rules)
}

#[cfg(not(all(windows, x86_desktop)))]
const fn follow_folders(_rules: Option<FolderRules>) -> bool {
   false
}

pub fn set_camera(owner: Owner, file: &Path) -> Result<(), String> {
   let mut held = CAMERA.lock().unwrap_or_else(PoisonError::into_inner);
   camera::show(Some(file))?;
   *held = Some(owner);
   Ok(())
}

pub fn set_layout(owner: Owner, pieces: &[ScreenPiece]) -> bool {
   let mut held = LAYOUT.lock().unwrap_or_else(PoisonError::into_inner);
   let drawn = layout::set(pieces);
   *held = Some(owner);
   drawn
}

pub fn release(owner: &Owner) {
   {
      let mut held = CAMERA.lock().unwrap_or_else(PoisonError::into_inner);
      if held.as_ref() == Some(owner) {
         *held = None;
         let _ = camera::show(None);
      }
   }
   {
      let mut held = FOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
      if held.as_ref() == Some(owner) {
         *held = None;
         follow_folders(None);
      }
   }
   {
      let mut held = LAYOUT.lock().unwrap_or_else(PoisonError::into_inner);
      if held.as_ref() == Some(owner) {
         *held = None;
         layout::set(&[]);
      }
   }
   {
      let mut held = SERVER_BAR.lock().unwrap_or_else(PoisonError::into_inner);
      if held.as_ref() == Some(owner) {
         *held = None;
         arrange::set_server_bar(&ServerBar::default());
      }
   }
   {
      let mut arranged = ARRANGED.lock().unwrap_or_else(PoisonError::into_inner);
      if arranged.as_ref() == Some(owner) {
         *arranged = None;
         arrange::apply(&Arrangement::default());
      }
   }
   let theme = THEME
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .is_some_and(|theme| &theme.owner == owner);
   if theme {
      clear_theme();
   }
   let fonts = FONTS.lock().unwrap_or_else(PoisonError::into_inner).as_ref() == Some(owner);
   if fonts {
      clear_fonts();
   }
   let mut emoji = EMOJI.lock().unwrap_or_else(PoisonError::into_inner);
   if emoji.as_ref() == Some(owner) {
      *emoji = None;
      crate::emoji_style::clear();
   }
}

const THEME_PLUGINS: [&str; 2] = ["desktop-themes", "shader-background"];

pub fn themes_shown() -> bool {
   mana_theme::saved_shown()
}

fn any_theme_plugin<'a>(plugins: impl IntoIterator<Item = (&'a str, bool)>) -> bool {
   plugins
      .into_iter()
      .any(|(name, on)| on && THEME_PLUGINS.contains(&name))
}

const fn saved_showing(theme: Option<&Owner>) -> bool {
   !matches!(theme, Some(Owner::Js(_) | Owner::Wasm(_)))
}

pub fn follow_theme_plugins() {
   let themed = any_theme_plugin(
      phoenix_runtime::plugins()
         .iter()
         .map(|plugin| (plugin.name.as_str(), plugin.state.is_on())),
   );
   if !mana_theme::show_saved(themed) {
      return;
   }
   log::info!(
      "themes: {}",
      if themed {
         "a theme plugin is on"
      } else {
         "no theme plugin is on"
      }
   );
   let restore = {
      let mut theme = THEME.lock().unwrap_or_else(PoisonError::into_inner);
      let restore = saved_showing(theme.as_ref().map(|theme| &theme.owner));
      if restore {
         *theme = None;
      }
      restore
   };
   if restore {
      if themed {
         std::thread::spawn(mana_theme::restore_persisted);
      } else {
         mana_theme::restore_persisted();
      }
   }
   crate::settings::refresh();
}

#[cfg(test)]
mod tests {
   use super::{
      Owner,
      any_theme_plugin,
      saved_showing,
   };

   #[test]
   fn only_an_enabled_theme_plugin_shows_themes() {
      assert!(!any_theme_plugin([]));
      assert!(!any_theme_plugin([
         ("desktop-themes", false),
         ("shader-background", false),
         ("font-changer", true),
      ]));
      assert!(any_theme_plugin([
         ("desktop-themes", true),
         ("shader-background", false)
      ]));
      assert!(any_theme_plugin([
         ("font-changer", false),
         ("shader-background", true)
      ]));
   }

   #[test]
   fn a_plugin_look_stays_over_the_saved_theme() {
      assert!(saved_showing(None));
      assert!(saved_showing(Some(&Owner::Settings)));
      assert!(!saved_showing(Some(&Owner::Wasm(3))));
      assert!(!saved_showing(Some(&Owner::Js("theme".to_owned()))));
   }

   #[test]
   fn turning_a_look_off_keeps_the_own_list_width() {
      let own = phoenix_runtime::Arrangement::default();
      assert_eq!(own.channels_width, 1.0);
      assert!(own.surfaces.is_none() && own.picture.is_none());
   }
}
