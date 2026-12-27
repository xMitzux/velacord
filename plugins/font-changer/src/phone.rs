use std::cell::Cell;

use crate::{
   ask,
   offer_restart,
   reason,
   row,
   velacord::plugin::{
      appearance::{
         Face,
         import_font,
         set_face,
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
         Value,
      },
      ui::toast,
   },
};

pub const FONT: &str = "font";
pub const IMPORT: &str = "import";

const DISCORD: &str = "discord";
const SYSTEM: &str = "system";
const IMPORTED: &str = "imported";

thread_local! {
   static WORN: Cell<Face> = const { Cell::new(Face::Discord) };
}

fn face(value: &str) -> Face {
   match value {
      SYSTEM => Face::System,
      IMPORTED => Face::Imported,
      _ => Face::Discord,
   }
}

fn chosen() -> Face {
   match settings::get(FONT) {
      Value::Text(value) => face(&value),
      Value::Switch(_) | Value::Number(_) | Value::None => Face::Discord,
   }
}

async fn wear(face: Face) -> Result<(), String> {
   set_face(face).await.map_err(reason)?;
   WORN.set(face);
   Ok(())
}

pub async fn start() -> Result<(), String> {
   let options = [
      (DISCORD, "Discord"),
      (SYSTEM, "System"),
      (IMPORTED, "Imported font"),
   ]
   .map(|(value, label)| Choice {
      value: value.to_owned(),
      label: label.to_owned(),
   });
   settings::define(&[
      row(
         FONT,
         "Font",
         "The font of Discord's text. System is the font of your phone",
         Kind::Select(Select {
            options: options.to_vec(),
            default: DISCORD.to_owned(),
         }),
      ),
      row(
         IMPORT,
         "Import font",
         "Pick a TTF or OTF file from your phone and use it",
         Kind::Button(None),
      ),
   ]);
   let chosen = chosen();
   if chosen == Face::Discord {
      return Ok(());
   }
   wear(chosen).await
}

async fn change(face: Face) -> bool {
   let worn = wear(face).await;
   if let Err(why) = &worn {
      write(Level::Warn, &format!("the font can't be changed: {why}"));
      toast(&format!("The font can't be changed. {why}"));
   }
   worn.is_ok()
}

async fn suggest_restart() {
   offer_restart("After a restart the new font is used everywhere.").await;
}

pub async fn changed(value: &str) {
   let face = face(value);
   if WORN.get() != face && change(face).await {
      suggest_restart().await;
   }
}

pub async fn import() {
   match import_font().await {
      Ok(true) => {
         if !change(Face::Imported).await {
            return;
         }
         if !settings::set(FONT, &Value::Text(IMPORTED.to_owned())) {
            write(Level::Warn, "the font choice can't be saved");
         }
         suggest_restart().await;
      },
      Ok(false) => {},
      Err(err) => {
         ask("The font wasn't imported", Some(&reason(err)), &["OK"]).await;
      },
   }
}
