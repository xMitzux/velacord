use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Trouble,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      On,
      Row,
   },
   screen,
};

const COPY_LINK: u32 = 1;
const PROFILES: &str = "https://discord.com/users/";

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

fn copy_link(user: u64) {
   screen::copy(&format!("{PROFILES}{user}"));
}

struct CopyUserUrls;

#[velacord_sdk::plugin(
   description: "Copies the link to someone's Discord profile when you right-click them",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for CopyUserUrls {
   async fn start() -> Result<(), String> {
      let entry = Row {
         face:       Choice {
            label:  "Copy User URL".to_owned(),
            icon:   Some(Icon::Named("Link".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      };
      let row = match menus::add(COPY_LINK, On::Person, &entry) {
         Err(Trouble::OtherSystem) => menus::add(COPY_LINK, Menu::Message, &entry)?,
         placed => placed?,
      };
      ROW.set(Some(row));
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      copy_link(id);
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.author() {
         Some(author) => copy_link(author),
         None => screen::toast("Couldn't tell who sent this message"),
      }
   }
}
