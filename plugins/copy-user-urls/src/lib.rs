use velacord_sdk::{
   Hold,
   Message,
   menus,
   menus::{
      On,
      Row,
   },
   screen,
};

const COPY_ITS_LINK: u32 = 1;
const PROFILES: &str = "https://discord.com/users/";

fn copy_its_link(user: u64) {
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
      let entry = Row::new("Copy the Profile's Link", "Link");
      menus::add_somewhere(COPY_ITS_LINK, On::Person, entry).hold()?;
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      copy_its_link(id);
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.author() {
         Some(author) => copy_its_link(author),
         None => screen::toast("Couldn't tell who sent this message"),
      }
   }
}
