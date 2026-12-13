use std::cell::RefCell;

use velacord::plugin::{
   entities::Message,
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      copy,
      toast,
   },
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
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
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
   grants: [],
   description: "Copies when a message was sent as a Discord timestamp that shows in everyone's own time zone",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for CopyMessageTimestamp {
   async fn init() -> Result<(), String> {
      let action = add_message_action(0, &MessageAction {
         row:         Choice {
            label:  "Copy timestamp".to_owned(),
            icon:   Some(Icon::Mana("Clock".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    STYLES.iter().map(|(label, _)| choice(label)).collect(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn message_action(_tag: u32, child: Option<u32>, message: &Message) {
      let Some(id) = message.id() else {
         toast("Couldn't read when this message was sent");
         return;
      };
      let index = child.and_then(|child| usize::try_from(child).ok()).unwrap_or(0);
      let style = STYLES.get(index).map_or("f", |(_, style)| *style);
      copy(&format!("<t:{}:{style}>", sent_seconds(id)));
      toast("Timestamp copied. Paste it in any message.");
   }
}
