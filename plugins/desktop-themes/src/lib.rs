mod on_light;
mod palettes;

use std::cell::RefCell;

use velacord_sdk::{
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   looks::{
      self,
      Look,
      LookTrouble,
   },
   options::{
      self,
      Choice,
      Control,
      Offer,
      OptionRow,
      Value,
   },
   screen,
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

fn reason(err: LookTrouble) -> String {
   match err {
      LookTrouble::OtherSystem => "this Discord version can't be themed".to_owned(),
      LookTrouble::Failed(reason) => reason,
   }
}

fn choice(value: &str, label: &str) -> Offer {
   Offer {
      value: value.to_owned(),
      label: label.to_owned(),
   }
}

fn choices() -> Result<Vec<Offer>, LookTrouble> {
   let mut choices = vec![choice(OFF, "Off")];
   choices.extend(palettes::names().map(|name| choice(name, name)));
   choices.extend(
      looks::themes()?
         .into_iter()
         .map(|theme| choice(&format!("{FILE}{}", theme.file), &theme.name)),
   );
   Ok(choices)
}

fn picked() -> String {
   match options::read(THEME) {
      Value::Text(picked) => picked,
      Value::Switch(_) | Value::Number(_) | Value::Nothing => OFF.to_owned(),
   }
}

fn look_of(picked: &str) -> Result<Option<Look>, String> {
   if picked == OFF {
      return Ok(None);
   }
   let look = if let Some(file) = picked.strip_prefix(FILE) {
      looks::use_theme(file)
   } else {
      let css = palettes::css(picked).ok_or_else(|| format!("there is no theme \"{picked}\""))?;
      looks::style(&css)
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
   if let Err(err) = looks::open_themes() {
      let why = reason(err);
      app::warn(&format!("the themes folder can't be opened: {why}"));
      screen::toast(&format!("The themes folder can't be opened: {why}"));
   }
}

struct DesktopThemes;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Gives Discord new colors: three finished themes, or your own .theme.css file (Desktop)",
   version: "0.2.3",
   author: "Velacord",
)]
impl Plugin for DesktopThemes {
   async fn start() -> Result<(), String> {
      let options = match choices() {
         Ok(options) => options,
         Err(err) => {
            app::note(&format!("no themes here: {}", reason(err)));
            return Ok(());
         },
      };
      options::show(&[
         OptionRow {
            key:         THEME.to_owned(),
            title:       "Theme".to_owned(),
            about: Some("A finished theme or one of your own files from the themes folder".to_owned()),
            control:        Control::Choice(Choice {
               offers: options,
               usual: OFF.to_owned(),
            }),
         },
         OptionRow {
            key:         FOLDER.to_owned(),
            title:       "Open themes folder".to_owned(),
            about: Some(
               "Put your .theme.css files here, then turn the plugin off and on to see them in the list".to_owned(),
            ),
            control:        Control::Button(None),
         },
      ]);
      let command = commands::add(
         0u32,
         "themes-folder",
         "Open the folder for your own themes",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /themes-folder: {}", err.name())))
      .ok();
      COMMAND.set(command);
      if let Err(why) = wear(picked()) {
         app::warn(&format!("the theme can't be shown: {why}"));
      }
      Ok(())
   }

   async fn changed(key: String, _value: Value) {
      if key != THEME {
         return;
      }
      if let Err(why) = wear(picked()) {
         app::warn(&format!("the theme can't be shown: {why}"));
         screen::toast(&format!("This theme can't be shown: {why}"));
      }
   }

   async fn pressed(key: String) {
      if key == FOLDER {
         show_folder();
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      show_folder();
      commands::Answer::Nothing
   }
}
