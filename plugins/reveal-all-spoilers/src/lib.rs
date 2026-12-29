use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   app,
   data::file_mark,
   events::{
      self,
      Event,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
};

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

fn spoiler_pairs(content: &str) -> usize {
   content.matches("||").count() / 2
}

fn spoiled_files(message: &Message) -> usize {
   message
      .list("attachments")
      .iter()
      .filter(|attachment| attachment.marked(file_mark::SPOILER))
      .count()
}

fn has_spoilers(message: &Message) -> bool {
   spoiler_pairs(&message.content().unwrap_or_default()) > 0 || spoiled_files(message) > 0
}

fn reveal(message: &Message) -> Result<usize, String> {
   let copy = message.copy().ok_or("this message can't be copied")?;
   let content = copy.content().unwrap_or_default();
   let mut revealed = spoiler_pairs(&content);
   if revealed > 0 {
      copy
         .put_text("content", &content.replace("||", ""))
         .map_err(|err| format!("{err:?}"))?;
   }
   for attachment in copy.list("attachments") {
      let flags = attachment.marks();
      if flags & file_mark::SPOILER != 0 {
         attachment
            .set_marks(flags & !file_mark::SPOILER)
            .map_err(|err| format!("{err:?}"))?;
         revealed += 1;
      }
   }
   if revealed > 0 {
      events::feed(Event::MessageUpdate, &copy.json(false)).map_err(|err| format!("{err:?}"))?;
   }
   Ok(revealed)
}

struct RevealAllSpoilers;

#[velacord_sdk::plugin(
   description: "Reveals every spoiler in a message at once, text and pictures, from the message menu",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for RevealAllSpoilers {
   async fn start() -> Result<(), String> {
      let action = menus::add(0u32, Menu::Message, &Row {
         face:       Choice {
            label:  "Reveal all spoilers".to_owned(),
            icon:   Some(Icon::Named("ImageSpoiler".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      has_spoilers(message)
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match reveal(message) {
         Ok(0) => screen::toast("This message has no spoilers left"),
         Ok(1) => screen::toast("Spoiler revealed"),
         Ok(count) => screen::toast(&format!("{count} spoilers revealed")),
         Err(err) => {
            app::warn(&format!("reveal-all-spoilers: {err}"));
            screen::toast("Couldn't reveal the spoilers in this message");
         },
      }
   }
}
