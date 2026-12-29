use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
};

const MENTION: u32 = 1;

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

fn author_id(message: &Message) -> Option<u64> {
   let from_webhook = message
      .at("webhook_id")
      .is_some_and(|webhook| webhook.as_text().is_some() || webhook.as_id().is_some());
   if from_webhook {
      return None;
   }
   message.at("author")?.id("id")
}

struct QuickMention;

#[velacord_sdk::plugin(
   description: "Puts a mention of the person who wrote a message into your message box, from the message menu",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for QuickMention {
   async fn start() -> Result<(), String> {
      let row = menus::add(MENTION, Menu::Message, &Row {
         face:       Choice {
            label:  "Quick Mention".to_owned(),
            icon:   Some(Icon::Named("At".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })?;
      ROW.set(Some(row));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      author_id(message).is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(author) = author_id(message) else {
         screen::toast("Nobody can be mentioned for this message");
         return;
      };
      if let Err(err) = screen::write(&format!("<@{author}> ")) {
         app::warn(&format!(
            "quick-mention: the message box took no text: {}",
            err.name()
         ));
         screen::toast("Couldn't put the mention into your message box");
      }
   }
}
