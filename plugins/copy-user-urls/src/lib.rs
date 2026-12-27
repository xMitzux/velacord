use std::cell::RefCell;

use velacord::plugin::{
   entities::Message,
   types::Icon,
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      UiError,
      add_menu_action,
      add_message_action,
      copy,
      toast,
   },
};

const COPY_LINK: u32 = 1;
const PROFILES: &str = "https://discord.com/users/";

thread_local! {
   static ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
}

fn copy_link(user: u64) {
   copy(&format!("{PROFILES}{user}"));
}

struct CopyUserUrls;

#[velacord_sdk::plugin(
   grants: [],
   description: "Copies the link to someone's Discord profile when you right-click them",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for CopyUserUrls {
   async fn init() -> Result<(), String> {
      let entry = MenuAction {
         row:         Choice {
            label:  "Copy User URL".to_owned(),
            icon:   Some(Icon::Mana("Link".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      };
      let row = match add_menu_action(COPY_LINK, MenuTarget::User, &entry) {
         Err(UiError::NotOnThisPlatform) => add_message_action(COPY_LINK, &entry)?,
         placed => placed?,
      };
      ROW.set(Some(row));
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      copy_link(id);
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.author().and_then(|author| author.id()) {
         Some(author) => copy_link(author),
         None => toast("Couldn't tell who sent this message"),
      }
   }
}
