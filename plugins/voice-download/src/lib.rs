use velacord_sdk::{
   Message,
   app,
   data::mark,
   menus,
   menus::{
      Choice,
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
   Choice::new(label).icon(icon)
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
      menus::keep(
         Hook::Download,
         Menu::Message,
         Row::of(choice("Download voice message", "Download"))
            .asking()
            .with(vec![
               choice("Open in browser to save", "WindowLaunch"),
               choice("Copy the Voice Message's Link", "Link"),
            ]),
      )?;
      Ok(())
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      recording_link(message).is_some()
   }

   async fn message_chosen(_tag: Hook, child: Option<u32>, message: &Message) {
      match recording_link(message) {
         Some(link) if child == Some(COPY_ROW) => {
            screen::copy(&link);
            screen::toast("The link of the voice message is copied");
         },
         Some(link) => open_in_browser(&link),
         None => screen::toast("This message has no recording"),
      }
   }
}
