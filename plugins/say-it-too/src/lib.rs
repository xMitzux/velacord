use velacord_sdk::{
   Message,
   app,
   menus,
   menus::{
      Menu,
      Row,
   },
   screen,
};

const LONGEST_MESSAGE: usize = 2000;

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
      menus::keep(
         0u32,
         Menu::Message,
         Row::new("Say it too", "ChatPlus").asking(),
      )?;
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      words_of(message).is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let text = words_of(message).unwrap_or_default();
      if text.chars().count() > LONGEST_MESSAGE {
         screen::toast("This message is too long to repeat");
      } else if let Err(err) = screen::write(&text) {
         app::note(&format!("say-it-too: insert: {}", err.name()));
         screen::copy(&text);
         screen::toast("Copied, paste it to say it too");
      }
   }
}
