use std::cell::RefCell;

use velacord::plugin::{
   entities::Message,
   log::{
      Level,
      write,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      insert_composer,
      toast,
   },
};

const MENTION: u32 = 1;

thread_local! {
   static ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
}

fn author_id(message: &Message) -> Option<u64> {
   let from_webhook = message
      .json()
      .get("webhook_id")
      .is_some_and(|webhook| webhook.text().is_some() || webhook.unsigned().is_some());
   if from_webhook {
      return None;
   }
   message.author()?.id()
}

struct QuickMention;

#[velacord_sdk::plugin(
   grants: [],
   description: "Puts a mention of the person who wrote a message into your message box, from the message menu",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for QuickMention {
   async fn init() -> Result<(), String> {
      let row = add_message_action(MENTION, &MessageAction {
         row:         Choice {
            label:  "Quick Mention".to_owned(),
            icon:   Some(Icon::Mana("At".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })?;
      ROW.set(Some(row));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      author_id(message).is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(author) = author_id(message) else {
         toast("Nobody can be mentioned for this message");
         return;
      };
      if let Err(err) = insert_composer(&format!("<@{author}> ")) {
         write(Level::Warn, &format!("quick-mention: the message box took no text: {}", err.name()));
         toast("Couldn't put the mention into your message box");
      }
   }
}
