use velacord_sdk::{
   app,
   looks,
   looks::{
      Look,
      LookTrouble,
   },
   menus::Choice,
   options,
   options::{
      OptionRow,
      Value,
   },
   screen,
};

const DISCORD: &str = "discord";
const APPLE: &str = "apple";

velacord_sdk::memory! {
   SHOWN: Option<Look>;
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

fn set_up_settings() {
   options::show(&[OptionRow::one_of(
      [
         "style",
         "Emoji style",
         "Apple pictures are downloaded once and kept on this PC.",
      ],
      DISCORD,
      &[[DISCORD, "Discord"], [APPLE, "Apple"]],
   )]);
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
   let answers = ["Restart now", "Not now"].map(Choice::new);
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
      set_up_settings();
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
