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

const MENTION: u32 = 1;

fn id_of_author(message: &Message) -> Option<u64> {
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
      menus::keep(
         MENTION,
         Menu::Message,
         Row::new("Quick Mention", "At").asking(),
      )?;
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      id_of_author(message).is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let written = id_of_author(message).map(|author| screen::write(&format!("<@{author}> ")));
      if let Some(Err(err)) = written {
         app::warn(&format!(
            "quick-mention: the message box took no text: {}",
            err.name()
         ));
         screen::toast("Couldn't put the mention into your message box");
      }
   }
}
