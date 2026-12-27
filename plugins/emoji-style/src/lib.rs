use std::cell::RefCell;

use velacord::plugin::{
   appearance::{
      Look,
      LookError,
      get_emoji_style,
      restart,
      set_emoji_style,
   },
   log::{
      Level,
      write,
   },
   settings::{
      self,
      Kind,
      Select,
      Spec,
      Value,
      define,
      get,
   },
   ui::{
      Choice,
      choose,
      toast,
   },
};

const DISCORD: &str = "discord";
const APPLE: &str = "apple";

thread_local! {
   static SHOWN: RefCell<Option<Look>> = const { RefCell::new(None) };
}

fn failed(err: &LookError) {
   match err {
      LookError::Failed(why) => {
         write(Level::Warn, why);
         toast(why);
      },
      LookError::NotOnThisPlatform => {
         toast("Emoji styles can't be changed in this Discord version yet.");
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
      settings::Choice {
         value: value.to_owned(),
         label: label.to_owned(),
      }
   };
   define(&[Spec {
      key:         "style".to_owned(),
      title:       "Emoji style".to_owned(),
      description: Some("Apple pictures are downloaded once and kept on this PC.".to_owned()),
      kind:        Kind::Select(Select {
         options: vec![option(DISCORD, "Discord"), option(APPLE, "Apple")],
         default: DISCORD.to_owned(),
      }),
   }]);
}

async fn show(style: &str) -> bool {
   SHOWN.set(None);
   if style != APPLE {
      return true;
   }
   if let Err(err) = get_emoji_style(style.to_owned()).await {
      failed(&err);
      return false;
   }
   match set_emoji_style(style) {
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
   match choose(Some(title), Some(reason), answers.to_vec()).await {
      Some(0) => restart().unwrap_or_else(|err| failed(&err)),
      _ => {},
   }
}

struct EmojiStyle;

#[velacord_sdk::plugin(
   platform: ["desktop"],
   grants: [],
   description: "Show Discord's emojis in another style, like Apple",
   warning: "Only when you pick Apple, downloads the Apple emoji pictures (about 20 MB) once, straight from jsDelivr (cdn.jsdelivr.net). jsDelivr sees your IP address, Velacord does not. The pictures are saved on this PC. They belong to Apple and are for personal use only. Nothing else is sent",
   version: "0.1.0",
   author: "Velacord",
)]
impl Plugin for EmojiStyle {
   async fn init() -> Result<(), String> {
      define_settings();
      if let Value::Text(saved) = get("style")
         && saved == APPLE
      {
         show(&saved).await;
      }
      Ok(())
   }

   async fn setting_changed(key: String, value: Value) {
      let Value::Text(style) = value else {
         return;
      };
      if key != "style" {
         return;
      }
      if style == APPLE {
         toast("Getting the Apple emojis. This can take a moment.");
      }
      if show(&style).await {
         ask_restart().await;
      }
   }
}
