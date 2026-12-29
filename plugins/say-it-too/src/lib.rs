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

const LONGEST_MESSAGE: usize = 2000;

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

fn words_of(message: &Message) -> Option<String> {
   message
      .content()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

struct SayItToo;

#[velacord_sdk::plugin(
   description: "Adds a Say it too row to messages that puts the same text into your message box, for joining in on a chant or a +1",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SayItToo {
   async fn start() -> Result<(), String> {
      let action = menus::add(0u32, Menu::Message, &Row {
         face:       Choice {
            label:  "Say it too".to_owned(),
            icon:   Some(Icon::Named("ChatPlus".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ROW.set(Some(action));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      words_of(message).is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(text) = words_of(message) else {
         screen::toast("This message has no text to repeat");
         return;
      };
      if text.chars().count() > LONGEST_MESSAGE {
         screen::toast("This message is too long to repeat");
         return;
      }
      if let Err(err) = screen::write(&text) {
         app::note(&format!("say-it-too: insert: {}", err.name()));
         screen::copy(&text);
         screen::toast("Copied, paste it to say it too");
      }
   }
}
