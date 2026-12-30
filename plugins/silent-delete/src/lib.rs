use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   Message,
   ToJson,
   app,
   menus,
   menus::{
      Menu,
      Row,
   },
   rest,
   rest::Method,
   screen,
};

const WAIT_BEFORE_DELETE_MS: u32 = 800;
const LONGEST_FILLER: usize = 2000;

velacord_sdk::options! {
   filler = line("."),
      "Text to write over the message",
      "The message is changed to this right before it is deleted";
}

velacord_sdk::memory! {
   IN_FLIGHT: HashSet<u64>;
}

fn own(message: &Message) -> bool {
   let me = app::me();
   me.is_some() && message.author() == me
}

fn filler() -> String {
   let chosen = Options::load().filler;
   let trimmed = chosen.trim();
   if trimmed.is_empty() {
      ".".to_owned()
   } else {
      trimmed.chars().take(LONGEST_FILLER).collect()
   }
}

async fn wipe_and_delete(channel: u64, id: u64) -> Result<(), &'static str> {
   let path = format!("/channels/{channel}/messages/{id}");
   let body = format!(r#"{{"content":{},"attachments":[]}}"#, filler().to_json());
   rest::finish(Method::Patch, path.clone(), Some(body))
      .await
      .map_err(|err| {
         app::warn(&format!("silent-delete: wipe: {err}"));
         "Couldn't write over this message, so it was not deleted"
      })?;
   app::sleep(WAIT_BEFORE_DELETE_MS).await;
   if let Err(err) = rest::finish(Method::Delete, path, None).await {
      app::warn(&format!("silent-delete: delete: {err}"));
      return Err(
         "The message was written over but couldn't be deleted. Please delete it yourself.",
      );
   }
   Ok(())
}

struct SilentDelete;

#[velacord_sdk::plugin(
   options: Options,
   description: "Writes over your message before deleting it, so message loggers keep the new text instead of what you wrote",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for SilentDelete {
   async fn start() -> Result<(), String> {
      let row = Row::new("Write over and delete", "Trash").risky().asking();
      menus::add(0u32, Menu::Message, &row).hold()?;
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      own(message)
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let told = match message.channel().zip(message.id("id")) {
         None => "Couldn't read this message",
         Some(_) if !own(message) => "You can only do this with your own messages",
         Some((channel, id)) => {
            if !IN_FLIGHT.with_borrow_mut(|pending| pending.insert(id)) {
               return;
            }
            let done = wipe_and_delete(channel, id).await;
            IN_FLIGHT.with_borrow_mut(|pending| pending.remove(&id));
            done.err().unwrap_or("Message written over and deleted")
         },
      };
      screen::toast(told);
   }
}
