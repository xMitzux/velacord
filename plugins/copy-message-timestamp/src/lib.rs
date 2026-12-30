use velacord_sdk::{
   Message,
   clock,
   menus,
   menus::{
      Choice,
      Menu,
      Row,
   },
   screen,
};

const STYLES: [(&str, &str); 5] = [
   ("Copy as date and time", "f"),
   ("Copy as time ago", "R"),
   ("Copy as short time", "t"),
   ("Copy as full date", "D"),
   ("Copy as long date and time", "F"),
];

fn sent_seconds(id: u64) -> u64 {
   clock::made(id) / clock::SECOND
}

struct CopyMessageTimestamp;

#[velacord_sdk::plugin(
   description: "Copies when a message was sent as a Discord timestamp that shows in everyone's own time zone",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for CopyMessageTimestamp {
   async fn start() -> Result<(), String> {
      menus::keep(
         0u32,
         Menu::Message,
         Row::new("Copy timestamp", "Clock").with(
            STYLES
               .iter()
               .map(|(label, _)| Choice::new(*label))
               .collect(),
         ),
      )?;
      Ok(())
   }

   async fn message_chosen(_tag: u32, child: Option<u32>, message: &Message) {
      let Some(id) = message.id("id") else {
         screen::toast("Couldn't read when this message was sent");
         return;
      };
      let index = child
         .and_then(|child| usize::try_from(child).ok())
         .unwrap_or(0);
      let style = STYLES.get(index).map_or("f", |(_, style)| *style);
      screen::copy(&format!("<t:{}:{style}>", sent_seconds(id)));
      screen::toast("Timestamp copied. Paste it in any message.");
   }
}
