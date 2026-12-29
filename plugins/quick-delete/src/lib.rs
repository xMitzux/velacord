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
   rest::{
      self,
      Method,
   },
   screen,
   tweaks::{
      self,
      Kept,
      Tweak,
   },
};

const DELETE: u32 = 1;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "showSuccessToast",
      title = "Show success notification",
      about = "Tells you when a message was deleted with Quick Delete in the menu. The trash button never does",
      usual = false
   )]
   show_success_toast: bool,
}

enum Way {
   HoverButton { _held: Kept },
   MenuRow { _row: Entry },
}

thread_local! {
   static WAY: RefCell<Option<Way>> = const { RefCell::new(None) };
}

fn is_mine(message: &Message) -> bool {
   let author = message.author();
   author.is_some() && author == app::me()
}

fn menu_row() -> Result<Way, String> {
   let row = menus::add(DELETE, Menu::Message, &Row {
      face:       Choice {
         label:  "Quick Delete".to_owned(),
         icon:   Some(Icon::Named("Trash".to_owned())),
         danger: true,
      },
      order:      0,
      asks_first: true,
      children:   Vec::new(),
   })?;
   Ok(Way::MenuRow { _row: row })
}

async fn delete(message: &Message) -> Result<(), String> {
   let (Some(channel), Some(id)) = (message.channel(), message.id("id")) else {
      return Err("Delete failed: this message can't be read".to_owned());
   };
   let answer = rest::send(
      Method::Delete,
      format!("/channels/{channel}/messages/{id}"),
      None,
   )
   .await
   .map_err(|err| {
      app::warn(&format!(
         "quick-delete: Discord was not reached: {}",
         err.name()
      ));
      "Delete failed: Discord could not be reached"
   })?;
   match answer.status {
      200..300 => Ok(()),
      status => Err(format!("Delete failed: Discord returned HTTP {status}")),
   }
}

struct QuickDelete;

#[velacord_sdk::plugin(
   options: Options,
   description: "Deletes a message with one click and no question: point at it and click the trash can. It is on every message you are allowed to delete, so also on messages from others where you can manage messages. Delete Message in the right-click menu still asks first. If Velacord can't add the trash can, the menu of your own messages has a Quick Delete entry instead",
   version: "1.2.1",
   author: "Velacord",
)]
impl Plugin for QuickDelete {
   async fn start() -> Result<(), String> {
      let way = match tweaks::take(Tweak::QuickDeleteButton) {
         Ok(held) => Way::HoverButton { _held: held },
         Err(err) => {
            app::note(&format!(
               "quick-delete: no trash button here, using the menu: {}",
               err.name()
            ));
            menu_row()?
         },
      };
      WAY.set(Some(way));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      is_mine(message)
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match delete(message).await {
         Ok(()) if Options::load().show_success_toast => screen::toast("Message deleted"),
         Ok(()) => {},
         Err(explanation) => screen::toast(&explanation),
      }
   }
}
