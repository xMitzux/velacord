use std::{
   path::Path,
   thread,
};

use phoenix_runtime::{
   Look,
   LookDenied,
   ThemeFacts,
};

use crate::{
   camera,
   emoji_style,
   looks::{
      self,
      Owner,
   },
   web_font,
   window_font,
   window_theme,
};

const NO_FONTS: &str = "Fonts can't be changed right now. Restart Discord and try again.";

fn needs(there: bool) -> Result<(), LookDenied> {
   there.then_some(()).ok_or(LookDenied::NotOnThisPlatform)
}

fn needs_fonts() -> Result<(), LookDenied> {
   let there = window_font::is_supported();
   there
      .then_some(())
      .ok_or_else(|| LookDenied::Failed(NO_FONTS.to_owned()))
}

pub fn set(id: u64, look: &Look) -> Result<(), LookDenied> {
   let owner = Owner::Wasm(id);
   match look {
      Look::Arrangement(arrangement) => looks::arrange(owner, arrangement),
      Look::CameraPicture(picture) => {
         needs(camera::ready())?;
         looks::set_camera(owner, picture).map_err(LookDenied::Failed)?;
      },
      Look::EmojiStyle(dir) => looks::set_emoji(owner, dir).map_err(LookDenied::Failed)?,
      Look::Folders(rules) => needs(looks::set_folders(owner, *rules))?,
      Look::Fonts { main, mono } => {
         needs(window_font::is_supported())?;
         looks::wear_fonts(owner, main, mono);
      },
      Look::Layout(pieces) => needs(looks::set_layout(owner, pieces))?,
      Look::ServerBar(bar) => needs(looks::set_server_bar(owner, bar))?,
      Look::ThemeCss(css) => {
         needs(window_theme::is_supported())?;
         if !looks::use_css(owner, css) {
            let why = "none of the CSS names a token Velacord knows";
            return Err(LookDenied::Failed(why.to_owned()));
         }
      },
      Look::ThemeCard(file) => looks::use_file(owner, file).map_err(LookDenied::Failed)?,
   }
   Ok(())
}

pub fn themes() -> Result<Vec<ThemeFacts>, LookDenied> {
   needs(window_theme::is_supported())?;
   let themes = window_theme::list(&looks::theme_folder())
      .into_iter()
      .map(|theme| {
         ThemeFacts {
            name:        theme.name,
            author:      theme.author,
            description: theme.description,
            file:        theme.file,
         }
      });
   Ok(themes.collect())
}

pub fn open_themes() {
   let folder = looks::theme_folder();
   thread::spawn(move || window_theme::show_directory(&folder));
}

pub fn fonts() -> Result<Vec<String>, LookDenied> {
   needs_fonts()?;
   Ok(window_font::families())
}

pub fn add_font(into: &Path, link: &str) -> Result<String, LookDenied> {
   needs(cfg!(windows))?;
   needs_fonts()?;
   web_font::add(into, link).map_err(LookDenied::Failed)
}

pub fn emoji_style(into: &Path) -> Result<u32, LookDenied> {
   needs(emoji_style::supported())?;
   emoji_style::prepare(into).map_err(LookDenied::Failed)
}
