use std::cell::RefCell;

use velacord::plugin::{
   entities::{
      AttachmentFlags,
      Message,
   },
   log::{
      Level,
      write,
   },
   rewrite::enqueue_update,
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      toast,
   },
};

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
}

fn spoiler_pairs(content: &str) -> usize {
   content.matches("||").count() / 2
}

fn spoiled_files(message: &Message) -> usize {
   message
      .attachments()
      .iter()
      .filter(|attachment| attachment.flags().contains(AttachmentFlags::IS_SPOILER))
      .count()
}

fn has_spoilers(message: &Message) -> bool {
   spoiler_pairs(&message.content().unwrap_or_default()) > 0 || spoiled_files(message) > 0
}

fn reveal(message: &Message) -> Result<usize, String> {
   let copy = message.detach().map_err(|err| format!("{err:?}"))?;
   let content = copy.content().unwrap_or_default();
   let mut revealed = spoiler_pairs(&content);
   if revealed > 0 {
      copy
         .set_content(&content.replace("||", ""))
         .map_err(|err| format!("{err:?}"))?;
   }
   for attachment in copy.attachments() {
      let flags = attachment.flags();
      if flags.contains(AttachmentFlags::IS_SPOILER) {
         attachment
            .set_flags(flags - AttachmentFlags::IS_SPOILER)
            .map_err(|err| format!("{err:?}"))?;
         revealed += 1;
      }
   }
   if revealed > 0 {
      enqueue_update(&copy).map_err(|err| format!("{err:?}"))?;
   }
   Ok(revealed)
}

struct RevealAllSpoilers;

#[velacord_sdk::plugin(
   grants: [rewrite],
   description: "Reveals every spoiler in a message at once, text and pictures, from the message menu",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for RevealAllSpoilers {
   async fn init() -> Result<(), String> {
      let action = add_message_action(0, &MessageAction {
         row:         Choice {
            label:  "Reveal all spoilers".to_owned(),
            icon:   Some(Icon::Mana("ImageSpoiler".to_owned())),
            danger: false,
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
      has_spoilers(message)
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match reveal(message) {
         Ok(0) => toast("This message has no spoilers left"),
         Ok(1) => toast("Spoiler revealed"),
         Ok(count) => toast(&format!("{count} spoilers revealed")),
         Err(err) => {
            write(Level::Warn, &format!("reveal-all-spoilers: {err}"));
            toast("Couldn't reveal the spoilers in this message");
         },
      }
   }
}
