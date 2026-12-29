use std::{
   path::Path,
   thread,
};

use phoenix_runtime::{
   Look,
   LookError,
   ThemeInfo,
};

use crate::{
   camera,
   emoji_style,
   gpui_font,
   gpui_theme,
   looks::{
      self,
      Owner,
   },
   web_font,
};

const NO_FONTS: &str = "Fonts can't be changed right now. Restart Discord and try again.";

fn needs(there: bool) -> Result<(), LookError> {
   there.then_some(()).ok_or(LookError::NotOnThisPlatform)
}

fn needs_fonts() -> Result<(), LookError> {
   let there = gpui_font::is_supported();
   there
      .then_some(())
      .ok_or_else(|| LookError::Failed(NO_FONTS.to_owned()))
}

pub fn set(id: u64, look: &Look) -> Result<(), LookError> {
   let owner = Owner::Wasm(id);
   match look {
      Look::Arrangement(arrangement) => looks::arrange(owner, arrangement),
      Look::CameraPicture(picture) => {
         needs(camera::ready())?;
         looks::set_camera(owner, picture).map_err(LookError::Failed)?;
      },
      Look::EmojiStyle(dir) => looks::set_emoji(owner, dir).map_err(LookError::Failed)?,
      Look::Folders(rules) => needs(looks::set_folders(owner, *rules))?,
      Look::Fonts { main, mono } => {
         needs(gpui_font::is_supported())?;
         looks::set_fonts(owner, main, mono);
      },
      Look::Layout(pieces) => needs(looks::set_layout(owner, pieces))?,
      Look::ServerBar(bar) => needs(looks::set_server_bar(owner, bar))?,
      Look::ThemeCss(css) => {
         needs(gpui_theme::is_supported())?;
         if !looks::set_css(owner, css) {
            let why = "the CSS sets no supported tokens";
            return Err(LookError::Failed(why.to_owned()));
         }
      },
      Look::ThemeCard(file) => looks::apply_file(owner, file).map_err(LookError::Failed)?,
   }
   Ok(())
}

pub fn themes() -> Result<Vec<ThemeInfo>, LookError> {
   needs(gpui_theme::is_supported())?;
   let themes = gpui_theme::list(&looks::themes_dir())
      .into_iter()
      .map(|theme| {
         ThemeInfo {
            name:        theme.name,
            author:      theme.author,
            description: theme.description,
            file:        theme.file,
         }
      });
   Ok(themes.collect())
}

pub fn open_themes() {
   let folder = looks::themes_dir();
   thread::spawn(move || gpui_theme::open_dir(&folder));
}

pub fn fonts() -> Result<Vec<String>, LookError> {
   needs_fonts()?;
   Ok(gpui_font::families())
}

pub fn add_font(into: &Path, link: &str) -> Result<String, LookError> {
   needs(cfg!(windows))?;
   needs_fonts()?;
   web_font::add(into, link).map_err(LookError::Failed)
}

pub fn emoji_style(into: &Path) -> Result<u32, LookError> {
   needs(emoji_style::supported())?;
   emoji_style::prepare(into).map_err(LookError::Failed)
}
