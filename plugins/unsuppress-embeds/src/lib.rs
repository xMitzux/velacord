use std::cell::RefCell;

use velacord::plugin::{
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   entities::{
      Message,
      MessageFlags,
   },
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
      toast,
   },
};

const TOGGLE: u32 = 1;
const FORBIDDEN: u16 = 403;

thread_local! {
   static ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
}

async fn toggle(message: &Message) -> Result<&'static str, &'static str> {
   let (Some(channel), Some(id)) = (message.channel(), message.id()) else {
      return Err("Could not update embeds");
   };
   let flags = message.flags() ^ MessageFlags::SUPPRESS_EMBEDS;
   let request = Write {
      method: WriteMethod::Patch,
      path:   format!("/channels/{channel}/messages/{id}"),
      body:   Some(format!("{{\"flags\":{}}}", message.encode_flags(flags))),
   };
   let status = match send(request).await {
      Ok(response) => response.status,
      Err(err) => {
         write(Level::Warn, &format!("unsuppress-embeds: Discord was not reached: {}", err.name()));
         return Err("Could not update embeds");
      },
   };
   match status {
      200..=299 if flags.contains(MessageFlags::SUPPRESS_EMBEDS) => Ok("Embeds suppressed"),
      200..=299 => Ok("Embeds unsuppressed"),
      FORBIDDEN => Err("Could not update embeds (missing permission)"),
      other => {
         write(Level::Warn, &format!("unsuppress-embeds: Discord answered {other}"));
         Err("Could not update embeds")
      },
   }
}

struct UnsuppressEmbeds;

#[velacord_sdk::plugin(
   grants: [discord_write],
   description: "Hides the preview under a link or brings it back, for everyone in the chat, from the message menu",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for UnsuppressEmbeds {
   async fn init() -> Result<(), String> {
      let row = add_message_action(TOGGLE, &MessageAction {
         row:         Choice {
            label:  "Toggle embed suppression".to_owned(),
            icon:   Some(Icon::Mana("Embed".to_owned())),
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
      message.flags().contains(MessageFlags::SUPPRESS_EMBEDS) || !message.embeds().is_empty()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match toggle(message).await {
         Ok(done) => toast(done),
         Err(reason) => toast(reason),
      }
   }
}
