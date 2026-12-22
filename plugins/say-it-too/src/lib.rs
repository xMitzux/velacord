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
      copy,
      insert_composer,
      toast,
   },
};

const LONGEST_MESSAGE: usize = 2000;

thread_local! {
   static ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
}

fn words_of(message: &Message) -> Option<String> {
   message
      .content()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

struct SayItToo;

#[velacord_sdk::plugin(
   grants: [],
   description: "Adds a Say it too row to messages that puts the same text into your message box, for joining in on a chant or a +1",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SayItToo {
   async fn init() -> Result<(), String> {
      let action = add_message_action(0, &MessageAction {
         row:         Choice {
            label:  "Say it too".to_owned(),
            icon:   Some(Icon::Mana("ChatPlus".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ROW.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      words_of(message).is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(text) = words_of(message) else {
         toast("This message has no text to repeat");
         return;
      };
      if text.chars().count() > LONGEST_MESSAGE {
         toast("This message is too long to repeat");
         return;
      }
      if let Err(err) = insert_composer(&text) {
         write(Level::Info, &format!("say-it-too: insert: {}", err.name()));
         copy(&text);
         toast("Copied, paste it to say it too");
      }
   }
}
