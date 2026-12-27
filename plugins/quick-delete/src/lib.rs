use std::cell::RefCell;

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

const DELETE: u32 = 1;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "showSuccessToast",
      title = "Show success notification",
      description = "Tells you when a message was deleted with Quick Delete in the menu. The trash button never does",
      default = false
   )]
   show_success_toast: bool,
}

enum Way {
   HoverButton { _held: Held },
   MenuRow { _row: Action },
}

thread_local! {
   static WAY: RefCell<Option<Way>> = const { RefCell::new(None) };
}

fn is_mine(message: &Message) -> bool {
   let author = message.author().and_then(|author| author.id());
   author.is_some() && author == current_user()
}

fn menu_row() -> Result<Way, String> {
   let row = add_message_action(DELETE, &MessageAction {
      row:         Choice {
         label:  "Quick Delete".to_owned(),
         icon:   Some(Icon::Mana("Trash".to_owned())),
         danger: true,
      },
      priority:    0,
      conditional: true,
      children:    Vec::new(),
   })?;
   Ok(Way::MenuRow { _row: row })
}

async fn delete(message: &Message) -> Result<(), String> {
   let (Some(channel), Some(id)) = (message.channel(), message.id()) else {
      return Err("Delete failed: this message can't be read".to_owned());
   };
   let answer = send(Write {
      method: WriteMethod::Delete,
      path:   format!("/channels/{channel}/messages/{id}"),
      body:   None,
   })
   .await
   .map_err(|err| {
      write(Level::Warn, &format!("quick-delete: Discord was not reached: {}", err.name()));
      "Delete failed: Discord could not be reached"
   })?;
   match answer.status {
      200..300 => Ok(()),
      status => Err(format!("Delete failed: Discord returned HTTP {status}")),
   }
}

struct QuickDelete;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write],
   min_velacord: "2026.12.26.2000",
   description: "Deletes a message with one click and no question: point at it and click the trash can. It is on every message you are allowed to delete, so also on messages from others where you can manage messages. Delete Message in the right-click menu still asks first. If Velacord can't add the trash can, the menu of your own messages has a Quick Delete entry instead",
   version: "1.2.0",
   author: "Velacord",
)]
impl Plugin for QuickDelete {
   async fn init() -> Result<(), String> {
      let way = match take(Tweak::QuickDeleteButton.name()) {
         Ok(held) => Way::HoverButton { _held: held },
         Err(err) => {
            write(Level::Info, &format!("quick-delete: no trash button here, using the menu: {}", err.name()));
            menu_row()?
         },
      };
      WAY.set(Some(way));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      is_mine(message)
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match delete(message).await {
         Ok(()) if Options::load().show_success_toast => toast("Message deleted"),
         Ok(()) => {},
         Err(explanation) => toast(&explanation),
      }
   }
}
