use std::cell::RefCell;

use velacord_sdk::{
   app,
   looks::{
      self,
      Look,
      LookTrouble,
   },
   menus::Choice,
   options::{
      self,
      Control,
      Offer,
      OptionRow,
      Value,
   },
   screen,
};

const DISCORD: &str = "discord";
const APPLE: &str = "apple";

thread_local! {
   static SHOWN: RefCell<Option<Look>> = const { RefCell::new(None) };
}

fn failed(err: &LookTrouble) {
   match err {
      LookTrouble::Failed(why) => {
         app::warn(why);
         screen::toast(why);
      },
      LookTrouble::OtherSystem => {
         screen::toast("Emoji styles can't be changed in this Discord version yet.");
      },
   }
}

fn row(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   None,
      danger: false,
   }
}

fn define_settings() {
   let option = |value: &str, label: &str| {
      Offer {
         value: value.to_owned(),
         label: label.to_owned(),
      }
   };
   options::show(&[OptionRow {
      key:     "style".to_owned(),
      title:   "Emoji style".to_owned(),
      about:   Some("Apple pictures are downloaded once and kept on this PC.".to_owned()),
      control: Control::Choice(options::Choice {
         offers: vec![option(DISCORD, "Discord"), option(APPLE, "Apple")],
         usual:  DISCORD.to_owned(),
      }),
   }]);
}

async fn show(style: &str) -> bool {
   SHOWN.set(None);
   if style != APPLE {
      return true;
   }
   if let Err(err) = looks::fetch_emoji(style.to_owned()).await {
      failed(&err);
      return false;
   }
   match looks::use_emoji(style) {
      Ok(look) => {
         SHOWN.set(Some(look));
         true
      },
      Err(err) => {
         failed(&err);
         false
      },
   }
}

async fn ask_restart() {
   let title = "Restart Discord?".to_owned();
   let reason = "Emojis already on screen change after a restart.".to_owned();
   let answers = ["Restart now", "Not now"].map(row);
   match screen::ask(Some(title), Some(reason), answers.to_vec()).await {
      Some(0) => looks::restart().unwrap_or_else(|err| failed(&err)),
      _ => {},
   }
}

struct EmojiStyle;

#[velacord_sdk::plugin(
   platform: ["desktop"],
   description: "Show Discord's emojis in another style, like Apple",
   warning: "Only when you pick Apple, downloads the Apple emoji pictures (about 20 MB) once, straight from jsDelivr (cdn.jsdelivr.net). jsDelivr sees your IP address, Velacord does not. The pictures are saved on this PC. They belong to Apple and are for personal use only. Nothing else is sent",
   version: "0.1.1",
   author: "Velacord",
)]
impl Plugin for EmojiStyle {
   async fn start() -> Result<(), String> {
      define_settings();
      if let Value::Text(saved) = options::read("style")
         && saved == APPLE
      {
         show(&saved).await;
      }
      Ok(())
   }

   async fn changed(key: String, value: Value) {
      let Value::Text(style) = value else {
         return;
      };
      if key != "style" {
         return;
      }
      if style == APPLE {
         screen::toast("Getting the Apple emojis. This can take a moment.");
      }
      if show(&style).await {
         ask_restart().await;
      }
   }
}
