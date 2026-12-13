use std::cell::RefCell;

use velacord::plugin::{
   entities::Message,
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

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
}

struct QuickMention;

#[velacord_sdk::plugin(
   grants: [],
   description: "Adds a message action that mentions the message's author in the message box",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for QuickMention {
   async fn init() -> Result<(), String> {
      let action = add_message_action(0, &MessageAction {
         row:         Choice {
            label:  "Quick Mention".to_owned(),
            icon:   Some(Icon::Mana("At".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(author) = message.author().and_then(|author| author.id()) else {
         return;
      };
      if let Err(err) = insert_composer(&format!("<@{author}> ")) {
         toast(&format!("Quick Mention: {}", err.name()));
      }
   }
}
