use std::cell::RefCell;

use crate::{
   ask,
   offer_restart,
   reason,
   row,
   velacord::plugin::{
      appearance::{
         Look,
         add_font,
         fonts,
         set_fonts,
      },
      host::running_on,
      json::Value as Json,
      log::{
         Level,
         write,
      },
      settings::{
         self,
         Kind,
         Value,
      },
      storage,
      types::Platform,
      ui::toast,
   },
};

pub const MAIN: &str = "main";
pub const MONO: &str = "mono";
pub const ADD: &str = "add";

const MOST_OFFERED: usize = 30;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Use {
   Main,
   Code,
}

impl Use {
   const fn key(self) -> &'static str {
      match self {
         Self::Main => MAIN,
         Self::Code => MONO,
      }
   }

   const fn question(self) -> &'static str {
      match self {
         Self::Main => "Which main font?",
         Self::Code => "Which code font?",
      }
   }
}

thread_local! {
   static WORN: RefCell<Option<Look>> = const { RefCell::new(None) };
}

fn quoted(text: &str) -> String {
   let mut quoted = String::with_capacity(text.len() + 2);
   quoted.push('"');
   for letter in text.chars().filter(|letter| !letter.is_control()) {
      if matches!(letter, '"' | '\\') {
         quoted.push('\\');
      }
      quoted.push(letter);
   }
   quoted.push('"');
   quoted
}

fn saved(what: Use) -> String {
   storage::get(what.key())
      .and_then(|saved| Json::parse(&saved)?.text())
      .unwrap_or_default()
}

fn typed(what: Use) -> String {
   match settings::get(what.key()) {
      Value::Text(text) => text,
      Value::Switch(_) | Value::Number(_) | Value::None => String::new(),
   }
}

fn save(what: Use, font: &str) -> bool {
   if font.is_empty() {
      storage::delete(what.key());
      return true;
   }
   match storage::set(what.key(), &quoted(font)) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("the font can't be saved: {}", err.name()));
         toast("The font couldn't be saved");
         false
      },
   }
}

fn show_in_field(what: Use, font: &str) {
   if typed(what) != font && !settings::set(what.key(), &Value::Text(font.to_owned())) {
      write(Level::Warn, "the font's name can't be shown in the settings");
   }
}

fn wear(installed: &[String]) {
   let usable = |what: Use| {
      let font = saved(what);
      if font.is_empty() || installed.contains(&font) {
         return font;
      }
      write(
         Level::Info,
         &format!("{font} is not loaded yet. It needs a restart of Discord, or it was removed"),
      );
      String::new()
   };
   let (main, code) = (usable(Use::Main), usable(Use::Code));
   if main.is_empty() && code.is_empty() {
      WORN.set(None);
      return;
   }
   match set_fonts(&main, &code) {
      Ok(look) => WORN.set(Some(look)),
      Err(err) => {
         let why = reason(err);
         write(Level::Warn, &format!("the fonts can't be changed: {why}"));
         toast(&format!("The fonts can't be changed. {why}"));
      },
   }
}

pub fn start(installed: &[String]) {
   let empty = || Kind::Text(String::new());
   let mut rows = vec![
      row(
         MAIN,
         "Main font",
         "For normal text. Type a part of the name of an installed font. An empty field means Discord's font",
         empty(),
      ),
      row(
         MONO,
         "Code font",
         "For code in messages. Type a part of the name of an installed font. An empty field means Discord's font",
         empty(),
      ),
   ];
   if running_on() == Platform::Windows {
      rows.push(row(
         ADD,
         "Add a font from a link",
         "A name or a link from Google Fonts, or a link to a .ttf or .otf file. The plugin downloads it once",
         empty(),
      ));
   }
   settings::define(&rows);
   for what in [Use::Main, Use::Code] {
      show_in_field(what, &saved(what));
   }
   wear(installed);
}

fn matching(installed: &[String], text: &str) -> Vec<String> {
   let wanted = text.to_lowercase();
   if let Some(exact) = installed.iter().find(|font| font.to_lowercase() == wanted) {
      return vec![exact.clone()];
   }
   installed
      .iter()
      .filter(|font| font.to_lowercase().contains(&wanted))
      .take(MOST_OFFERED)
      .cloned()
      .collect()
}

async fn pick(what: Use, found: Vec<String>) -> Option<String> {
   if found.len() < 2 {
      return found.into_iter().next();
   }
   let names = found.iter().map(String::as_str).collect::<Vec<_>>();
   let picked = ask(what.question(), None, &names).await?;
   found.into_iter().nth(picked)
}

pub async fn search(what: Use, text: &str) {
   let text = text.trim();
   let before = saved(what);
   if text == before {
      return;
   }
   let installed = match fonts() {
      Ok(installed) => installed,
      Err(err) => {
         toast(&reason(err));
         return;
      },
   };
   if text.is_empty() {
      if save(what, "") {
         wear(&installed);
      }
      return;
   }
   let found = matching(&installed, text);
   if found.is_empty() {
      let message = format!(
         "No installed font has \"{text}\" in its name. Install the font first and restart Discord."
      );
      ask("No fonts found", Some(&message), &["OK"]).await;
      show_in_field(what, &before);
      return;
   }
   let Some(font) = pick(what, found).await else {
      show_in_field(what, &before);
      return;
   };
   if save(what, &font) {
      wear(&installed);
      show_in_field(what, &font);
   }
}

pub async fn add(link: &str) {
   let link = link.trim();
   if link.is_empty() {
      return;
   }
   toast("Downloading the font");
   let font = match add_font(link.to_owned()).await {
      Ok(font) => font,
      Err(err) => {
         ask("The font wasn't added", Some(&reason(err)), &["OK"]).await;
         return;
      },
   };
   if !settings::set(ADD, &Value::Text(String::new())) {
      write(Level::Warn, "the link field can't be emptied");
   }
   let places: &[Use] = match ask(
      &format!("{font} was added"),
      Some("Where should Discord use it?"),
      &["Main font", "Code font", "Both", "Not now"],
   )
   .await
   {
      Some(0) => &[Use::Main],
      Some(1) => &[Use::Code],
      Some(2) => &[Use::Main, Use::Code],
      _ => return,
   };
   for what in places {
      if save(*what, &font) {
         show_in_field(*what, &font);
      }
   }
   offer_restart(&format!("Discord shows {font} after a restart.")).await;
}
