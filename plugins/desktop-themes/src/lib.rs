mod on_light;
mod palettes;

use std::cell::RefCell;

use velacord::plugin::{
   appearance::{
      Look,
      LookError,
      apply_theme,
      open_themes_folder,
      theme_css,
      themes,
   },
   commands::{
      Command,
      Outcome,
      register,
   },
   log::{
      Level,
      write,
   },
   settings::{
      self,
      Choice,
      Kind,
      Select,
      Spec,
      Value,
   },
   types::Place,
   ui::toast,
};

const THEME: &str = "theme";
const FOLDER: &str = "openThemesDir";
const OFF: &str = "off";
const FILE: &str = "file:";

#[derive(Default)]
struct Worn {
   choice: String,
   look:   Option<Look>,
}

thread_local! {
   static WORN: RefCell<Worn> = RefCell::default();
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn reason(err: LookError) -> String {
   match err {
      LookError::NotOnThisPlatform => "this Discord version can't be themed".to_owned(),
      LookError::Failed(reason) => reason,
   }
}

fn choice(value: &str, label: &str) -> Choice {
   Choice {
      value: value.to_owned(),
      label: label.to_owned(),
   }
}

fn choices() -> Result<Vec<Choice>, LookError> {
   let mut choices = vec![choice(OFF, "Off")];
   choices.extend(palettes::names().map(|name| choice(name, name)));
   choices.extend(
      themes()?
         .into_iter()
         .map(|theme| choice(&format!("{FILE}{}", theme.file), &theme.name)),
   );
   Ok(choices)
}

fn picked() -> String {
   match settings::get(THEME) {
      Value::Text(picked) => picked,
      Value::Switch(_) | Value::Number(_) | Value::None => OFF.to_owned(),
   }
}

fn look_of(picked: &str) -> Result<Option<Look>, String> {
   if picked == OFF {
      return Ok(None);
   }
   let look = if let Some(file) = picked.strip_prefix(FILE) {
      apply_theme(file)
   } else {
      let css = palettes::css(picked).ok_or_else(|| format!("there is no theme \"{picked}\""))?;
      theme_css(&css)
   };
   look.map(Some).map_err(reason)
}

fn wear(picked: String) -> Result<(), String> {
   if WORN.with_borrow(|worn| worn.look.is_some() && worn.choice == picked) {
      return Ok(());
   }
   let look = look_of(&picked)?;
   WORN.set(Worn {
      choice: picked,
      look,
   });
   Ok(())
}

fn show_folder() {
   if let Err(err) = open_themes_folder() {
      let why = reason(err);
      write(Level::Warn, &format!("the themes folder can't be opened: {why}"));
      toast(&format!("The themes folder can't be opened: {why}"));
   }
}

struct DesktopThemes;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   description: "Gives Discord new colors: three finished themes, or your own .theme.css file (Desktop)",
   version: "0.2.3",
   author: "Velacord",
)]
impl Plugin for DesktopThemes {
   async fn init() -> Result<(), String> {
      let options = match choices() {
         Ok(options) => options,
         Err(err) => {
            write(Level::Info, &format!("no themes here: {}", reason(err)));
            return Ok(());
         },
      };
      settings::define(&[
         Spec {
            key:         THEME.to_owned(),
            title:       "Theme".to_owned(),
            description: Some("A finished theme or one of your own files from the themes folder".to_owned()),
            kind:        Kind::Select(Select {
               options,
               default: OFF.to_owned(),
            }),
         },
         Spec {
            key:         FOLDER.to_owned(),
            title:       "Open themes folder".to_owned(),
            description: Some(
               "Put your .theme.css files here, then turn the plugin off and on to see them in the list".to_owned(),
            ),
            kind:        Kind::Button(None),
         },
      ]);
      let command = register(0, "themes-folder", "Open the folder for your own themes", None)
         .inspect_err(|err| write(Level::Info, &format!("no /themes-folder: {}", err.name())))
         .ok();
      COMMAND.set(command);
      if let Err(why) = wear(picked()) {
         write(Level::Warn, &format!("the theme can't be shown: {why}"));
      }
      Ok(())
   }

   async fn setting_changed(key: String, _value: Value) {
      if key != THEME {
         return;
      }
      if let Err(why) = wear(picked()) {
         write(Level::Warn, &format!("the theme can't be shown: {why}"));
         toast(&format!("This theme can't be shown: {why}"));
      }
   }

   async fn setting_pressed(key: String) {
      if key == FOLDER {
         show_folder();
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      show_folder();
      Outcome::None
   }
}
