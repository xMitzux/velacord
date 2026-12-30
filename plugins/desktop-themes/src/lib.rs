mod on_light;
mod palettes;

use velacord_sdk::{
   app,
   commands,
   commands::{
      Call,
      Slash,
   },
   looks,
   looks::{
      Look,
      LookTrouble,
   },
   options,
   options::{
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

velacord_sdk::memory! {
   WORN: Worn;
}

fn reason(err: LookTrouble) -> String {
   match err {
      LookTrouble::OtherSystem => "themes don't work with this Discord".to_owned(),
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
      let css = palettes::css(picked).ok_or_else(|| format!("no theme is called \"{picked}\""))?;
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

fn reveal_folder() {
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
         OptionRow::of(
            [
               THEME,
               "Theme",
               "A finished theme or one of your own files from the themes folder",
            ],
            Control::Choice(Choice {
               offers: options,
               usual:  OFF.to_owned(),
            }),
         ),
         OptionRow::button([
            FOLDER,
            "Show the Themes Folder",
            "Put your .theme.css files here, then turn the plugin off and on to see them in the list",
         ]),
      ]);
      Slash::new("themes-folder", "Open the folder for your own themes").offer(0u32);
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
         reveal_folder();
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      reveal_folder();
      commands::Answer::Nothing
   }
}
