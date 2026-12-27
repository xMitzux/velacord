mod desktop;
mod phone;

use velacord::plugin::{
   appearance::{
      LookError,
      fonts,
      restart,
   },
   http::require_grant,
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      Value,
   },
   ui::{
      Choice,
      choose,
      toast,
   },
};

fn reason(err: LookError) -> String {
   match err {
      LookError::NotOnThisPlatform => "It doesn't work on this device.".to_owned(),
      LookError::Failed(reason) => reason,
   }
}

fn row(key: &str, title: &str, description: &str, kind: Kind) -> Spec {
   Spec {
      key: key.to_owned(),
      title: title.to_owned(),
      description: Some(description.to_owned()),
      kind,
   }
}

async fn ask(title: &str, message: Option<&str>, answers: &[&str]) -> Option<usize> {
   let choices = answers
      .iter()
      .map(|answer| Choice {
         label:  (*answer).to_owned(),
         icon:   None,
         danger: false,
      })
      .collect();
   let picked = choose(Some(title.to_owned()), message.map(str::to_owned), choices).await?;
   usize::try_from(picked).ok()
}

async fn offer_restart(message: &str) {
   if ask("Restart Discord?", Some(message), &["Restart", "Later"]).await != Some(0) {
      return;
   }
   if let Err(err) = restart() {
      let why = reason(err);
      write(Level::Warn, &format!("Discord didn't restart: {why}"));
      toast("Discord couldn't restart. Close it and open it again");
   }
}

struct FontChanger;

#[velacord_sdk::plugin(
   platform: ["android", "desktop"],
   grants: [http],
   description: "Lets you read Discord in another font: one from your computer, one from Google Fonts on Windows, or a font file on Android",
   warning: "Only when you add a font from a link, downloads it straight from Google Fonts or the link you paste. They see your IP address, Velacord does not. The font is saved on this PC and added to your Windows fonts, so other programs can use it too. Nothing else is sent",
   version: "0.3.1",
   author: "Velacord",
)]
impl Plugin for FontChanger {
   async fn init() -> Result<(), String> {
      require_grant();
      match fonts() {
         Ok(installed) => {
            desktop::start(&installed);
            Ok(())
         },
         Err(LookError::NotOnThisPlatform) => phone::start().await,
         Err(LookError::Failed(reason)) => Err(reason),
      }
   }

   async fn setting_changed(key: String, value: Value) {
      let Value::Text(text) = value else {
         return;
      };
      match key.as_str() {
         desktop::MAIN => desktop::search(desktop::Use::Main, &text).await,
         desktop::MONO => desktop::search(desktop::Use::Code, &text).await,
         desktop::ADD => desktop::add(&text).await,
         phone::FONT => phone::changed(&text).await,
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      if key == phone::IMPORT {
         phone::import().await;
      }
   }
}
