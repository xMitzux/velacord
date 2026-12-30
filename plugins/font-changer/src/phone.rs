use velacord_sdk::{
   app,
   looks::{
      self,
      Lettering,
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

use crate::{
   ask,
   ask_whether_to_restart,
   reason,
};

pub const FONT: &str = "font";
pub const IMPORT: &str = "import";

const DISCORD: &str = "discord";
const SYSTEM: &str = "system";
const IMPORTED: &str = "imported";

velacord_sdk::memory! {
   WORN: Cell<Lettering> = Lettering::Usual;
}

fn face(value: &str) -> Lettering {
   match value {
      SYSTEM => Lettering::System,
      IMPORTED => Lettering::Imported,
      _ => Lettering::Usual,
   }
}

fn chosen() -> Lettering {
   match options::read(FONT) {
      Value::Text(value) => face(&value),
      Value::Switch(_) | Value::Number(_) | Value::Nothing => Lettering::Usual,
   }
}

async fn wear(face: Lettering) -> Result<(), String> {
   looks::letter(face).await.map_err(reason)?;
   WORN.set(face);
   Ok(())
}

pub async fn start() -> Result<(), String> {
   let options = [
      (DISCORD, "Discord"),
      (SYSTEM, "System"),
      (IMPORTED, "Imported font"),
   ]
   .map(|(value, label)| {
      Offer {
         value: value.to_owned(),
         label: label.to_owned(),
      }
   });
   options::show(&[
      OptionRow::of(
         [
            FONT,
            "Font",
            "The font of Discord's text. System is the font of your phone",
         ],
         Control::Choice(Choice {
            offers: options.to_vec(),
            usual:  DISCORD.to_owned(),
         }),
      ),
      OptionRow::of(
         [
            IMPORT,
            "Import font",
            "Use a TTF or OTF file you have on your phone",
         ],
         Control::Button(None),
      ),
   ]);
   let chosen = chosen();
   if chosen == Lettering::Usual {
      return Ok(());
   }
   wear(chosen).await
}

async fn change(face: Lettering) -> bool {
   let worn = wear(face).await;
   if let Err(why) = &worn {
      app::warn(&format!("the font can't be changed: {why}"));
      screen::toast(&format!("The font can't be changed. {why}"));
   }
   worn.is_ok()
}

async fn suggest_restart() {
   ask_whether_to_restart("After a restart the new font is used everywhere.").await;
}

pub async fn changed(value: &str) {
   let face = face(value);
   if WORN.get() != face && change(face).await {
      suggest_restart().await;
   }
}

pub async fn import() {
   match looks::import_font().await {
      Ok(true) => {
         if !change(Lettering::Imported).await {
            return;
         }
         if !options::change(FONT, &Value::Text(IMPORTED.to_owned())) {
            app::warn("the font choice can't be saved");
         }
         suggest_restart().await;
      },
      Ok(false) => {},
      Err(err) => {
         ask("The font wasn't imported", Some(&reason(err)), &["OK"]).await;
      },
   }
}
