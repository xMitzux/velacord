use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord::plugin::{
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   entities::Message,
   host::current_user,
   log::{
      Level,
      write,
   },
   tweaks::{
      Held,
      take,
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
use velacord_sdk::Tweak;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "showSuccessToast",
      title = "Show success notification",
      description = "Show a notification after a message is deleted",
      default = false
   )]
   show_success_toast: bool,
}

thread_local! {
   static BUTTON: RefCell<Option<Held>> = const { RefCell::new(None) };
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static IN_FLIGHT: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

fn own(message: &Message) -> bool {
   let me = current_user();
   me.is_some() && message.author().and_then(|author| author.id()) == me
}

async fn delete(channel: u64, id: u64) -> Result<(), String> {
   let request = Write {
      method: WriteMethod::Delete,
      path:   format!("/channels/{channel}/messages/{id}"),
      body:   None,
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) => Ok(()),
      Ok(response) => Err(format!("Discord returned HTTP {}", response.status)),
      Err(err) => Err(format!("{err:?}")),
   }
}

struct QuickDelete;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write],
   min_velacord: "2026.12.26.2000",
   description: "Adds a trash button to the bar that shows when you hover a message you are allowed to delete. One click deletes it, without a confirmation. That includes messages from others if you can manage messages in that channel. Delete Message in the right-click menu still asks first. Where Velacord can't add the button, Quick Delete is in the menu of your own messages instead",
   version: "1.2.0",
   author: "Velacord",
)]
impl Plugin for QuickDelete {
   async fn init() -> Result<(), String> {
      match take(Tweak::QuickDeleteButton.name()) {
         Ok(held) => {
            BUTTON.set(Some(held));
            return Ok(());
         },
         Err(err) => {
            write(Level::Info, &format!("quick-delete: {}, using the menu entry", err.name()));
         },
      }
      let action = add_message_action(0, &MessageAction {
         row:         Choice {
            label:  "Quick Delete".to_owned(),
            icon:   Some(Icon::Mana("Trash".to_owned())),
            danger: true,
         },
         priority:    0,
         conditional: true,
         children:    vec![],
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      own(message)
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let (Some(channel), Some(id)) = (message.channel(), message.id()) else {
         toast("Unable to identify message");
         return;
      };
      if !IN_FLIGHT.with_borrow_mut(|pending| pending.insert(id)) {
         return;
      }
      let result = delete(channel, id).await;
      IN_FLIGHT.with_borrow_mut(|pending| pending.remove(&id));
      match result {
         Ok(()) if Options::load().show_success_toast => toast("Message deleted"),
         Ok(()) => {},
         Err(reason) => {
            write(Level::Warn, &format!("quick-delete: {reason}"));
            toast(&format!("Delete failed: {reason}"));
         },
      }
   }
}
