use std::cell::RefCell;

use velacord::plugin::{
   entities::{
      Message,
      MessageFlags,
   },
   log::{
      Level,
      write,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      copy,
      open_url,
      toast,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Download,
}

const OPEN_IN_BROWSER: u32 = 0;
const COPY_LINK: u32 = 1;

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
}

fn voice_file(message: &Message) -> Option<String> {
   if !message.flags().contains(MessageFlags::IS_VOICE_MESSAGE) {
      return None;
   }
   message
      .attachments()
      .iter()
      .find_map(|attachment| attachment.url().or_else(|| attachment.proxy_url()))
}

fn row(label: &str, icon: Option<&str>) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   icon.map(|name| Icon::Mana(name.to_owned())),
      danger: false,
   }
}

struct VoiceDownload;

#[velacord_sdk::plugin(
   grants: [],
   tags: Hook,
   description: "Lets you download voice messages from the message menu",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for VoiceDownload {
   async fn init() -> Result<(), String> {
      let action = add_message_action(Hook::Download.into(), &MessageAction {
         row:         row("Download voice message", Some("Headphones")),
         priority:    0,
         conditional: true,
         children:    vec![
            row("Open in browser to save", None),
            row("Copy voice message link", None),
         ],
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      voice_file(message).is_some()
   }

   async fn message_action(_tag: Hook, child: Option<u32>, message: &Message) {
      let Some(url) = voice_file(message) else {
         toast("This voice message has no file to download");
         return;
      };
      if child == Some(COPY_LINK) {
         copy(&url);
         toast("Voice message link copied");
         return;
      }
      if child.is_some() && child != Some(OPEN_IN_BROWSER) {
         return;
      }
      match open_url(&url) {
         Ok(()) => toast("Opening the voice message in your browser, save it from there"),
         Err(err) => {
            write(Level::Warn, &format!("voice-download: {}", err.name()));
            copy(&url);
            toast("Couldn't open your browser, so the link was copied instead");
         },
      }
   }
}
