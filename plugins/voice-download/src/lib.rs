use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   app,
   data::mark,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
};

const COPY_ROW: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Download,
}

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

fn recording_in(message: &Message) -> Option<String> {
   if !message.marked(mark::VOICE_MESSAGE) {
      return None;
   }
   message.list("attachments").first()?.text("url")
}

fn recording_link(message: &Message) -> Option<String> {
   recording_in(message).or_else(|| {
      message
         .list("message_snapshots/*/message")
         .iter()
         .find_map(recording_in)
   })
}

fn open_in_browser(link: &str) {
   if let Err(err) = screen::open_link(link) {
      app::warn(&format!(
         "voice-download: the browser did not open: {}",
         err.name()
      ));
      screen::copy(link);
      screen::toast("Your browser didn't open, so the link was copied");
   }
}

fn choice(label: &str, icon: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   Some(Icon::Named(icon.to_owned())),
      danger: false,
   }
}

struct VoiceDownload;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Opens the file of a voice message in your browser so you can save it, or copies its link",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for VoiceDownload {
   async fn start() -> Result<(), String> {
      let row = menus::add(Hook::Download, Menu::Message, &Row {
         face:       choice("Download voice message", "Download"),
         order:      0,
         asks_first: true,
         children:   vec![
            choice("Open in browser to save", "WindowLaunch"),
            choice("Copy voice message link", "Link"),
         ],
      })?;
      ROW.set(Some(row));
      Ok(())
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      recording_link(message).is_some()
   }

   async fn message_chosen(_tag: Hook, child: Option<u32>, message: &Message) {
      let Some(link) = recording_link(message) else {
         screen::toast("This message has no recording");
         return;
      };
      if child == Some(COPY_ROW) {
         screen::copy(&link);
         screen::toast("Voice message link copied");
      } else {
         open_in_browser(&link);
      }
   }
}
