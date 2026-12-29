use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
};

const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;

const STYLES: [(&str, &str); 5] = [
   ("Copy as date and time", "f"),
   ("Copy as time ago", "R"),
   ("Copy as short time", "t"),
   ("Copy as full date", "D"),
   ("Copy as long date and time", "F"),
];

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

fn sent_seconds(id: u64) -> u64 {
   ((id >> 22) + DISCORD_EPOCH_MS) / 1000
}

fn choice(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   None,
      danger: false,
   }
}

struct CopyMessageTimestamp;

#[velacord_sdk::plugin(
   description: "Copies when a message was sent as a Discord timestamp that shows in everyone's own time zone",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for CopyMessageTimestamp {
   async fn start() -> Result<(), String> {
      let action = menus::add(0u32, Menu::Message, &Row {
         face:       Choice {
            label:  "Copy timestamp".to_owned(),
            icon:   Some(Icon::Named("Clock".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   STYLES.iter().map(|(label, _)| choice(label)).collect(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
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
