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

const COPY_ROW: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Download,
}

thread_local! {
   static ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
}

fn recording_in(message: &Message) -> Option<String> {
   if !message.flags().contains(MessageFlags::IS_VOICE_MESSAGE) {
      return None;
   }
   message.attachments().first()?.url()
}

fn recording_link(message: &Message) -> Option<String> {
   recording_in(message).or_else(|| message.snapshots().iter().find_map(recording_in))
}

fn open_in_browser(link: &str) {
   if let Err(err) = open_url(link) {
      write(Level::Warn, &format!("voice-download: the browser did not open: {}", err.name()));
      copy(link);
      toast("Your browser didn't open, so the link was copied");
   }
}

fn choice(label: &str, icon: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   Some(Icon::Mana(icon.to_owned())),
      danger: false,
   }
}

struct VoiceDownload;

#[velacord_sdk::plugin(
   grants: [],
   tags: Hook,
   description: "Opens the file of a voice message in your browser so you can save it, or copies its link",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for VoiceDownload {
   async fn init() -> Result<(), String> {
      let row = add_message_action(Hook::Download.into(), &MessageAction {
         row:         choice("Download voice message", "Download"),
         priority:    0,
         conditional: true,
         children:    vec![
            choice("Open in browser to save", "WindowLaunch"),
            choice("Copy voice message link", "Link"),
         ],
      })?;
      ROW.set(Some(row));
      Ok(())
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      recording_link(message).is_some()
   }

   async fn message_action(_tag: Hook, child: Option<u32>, message: &Message) {
      let Some(link) = recording_link(message) else {
         toast("This message has no recording");
         return;
      };
      if child == Some(COPY_ROW) {
         copy(&link);
         toast("Voice message link copied");
      } else {
         open_in_browser(&link);
      }
   }
}
