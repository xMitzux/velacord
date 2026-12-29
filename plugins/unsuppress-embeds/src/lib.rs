use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   app,
   data::mark,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   rest::{
      self,
      Method,
   },
   screen,
};

const TOGGLE: u32 = 1;
const FORBIDDEN: u16 = 403;

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

async fn toggle(message: &Message) -> Result<&'static str, &'static str> {
   let (Some(channel), Some(id)) = (message.channel(), message.id("id")) else {
      return Err("Could not update embeds");
   };
   let flags = message.marks() ^ mark::EMBEDS_HIDDEN;
   let status = match rest::send(
      Method::Patch,
      format!("/channels/{channel}/messages/{id}"),
      Some(format!("{{\"flags\":{}}}", flags)),
   )
   .await
   {
      Ok(response) => response.status,
      Err(err) => {
         app::warn(&format!(
            "unsuppress-embeds: Discord was not reached: {}",
            err.name()
         ));
         return Err("Could not update embeds");
      },
   };
   match status {
      200..=299 if (flags & mark::EMBEDS_HIDDEN != 0) => Ok("Embeds suppressed"),
      200..=299 => Ok("Embeds unsuppressed"),
      FORBIDDEN => Err("Could not update embeds (missing permission)"),
      other => {
         app::warn(&format!("unsuppress-embeds: Discord answered {other}"));
         Err("Could not update embeds")
      },
   }
}

struct UnsuppressEmbeds;

#[velacord_sdk::plugin(
   description: "Hides the preview under a link or brings it back, for everyone in the chat, from the message menu",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for UnsuppressEmbeds {
   async fn start() -> Result<(), String> {
      let row = menus::add(TOGGLE, Menu::Message, &Row {
         face:       Choice {
            label:  "Toggle embed suppression".to_owned(),
            icon:   Some(Icon::Named("Embed".to_owned())),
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
      message.marked(mark::EMBEDS_HIDDEN) || !message.list("embeds").is_empty()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match toggle(message).await {
         Ok(done) => screen::toast(done),
         Err(reason) => screen::toast(reason),
      }
   }
}
