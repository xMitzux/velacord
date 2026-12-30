use velacord_sdk::{
   Message,
   Tree,
   clock,
   data::Kind,
   history,
   menus,
   menus::{
      Choice,
      Menu,
      Row,
   },
   names,
   screen,
};

const ACTION: u32 = 1;
const FROM_HERE: u32 = 0;
const BEFORE_HERE: u32 = 1;
const MOST_AFTER: usize = 300;
const BEFORE_COUNT: usize = 50;

velacord_sdk::options! {
   file_links = switch(off),
      "Include links to files",
      "Adds the link of each picture or file after its name";

   dates = switch(on),
      "Add a line for each new day",
      "Writes the date above the first message of every day";
}

velacord_sdk::memory! {
   BUSY: bool;
}

fn line_for(message: &Tree, options: &Options) -> Option<(u64, String)> {
   let id = message.id("id")?;
   let at = clock::made(id);
   let mut text = message.text("content").unwrap_or_default();
   for attachment in message.list("attachments") {
      let name = attachment
         .word("filename")
         .unwrap_or_else(|| "file".to_owned());
      let piece = match attachment.word("url") {
         Some(url) if options.file_links => format!("[{name}: {url}]"),
         _ => format!("[{name}]"),
      };
      if !text.is_empty() {
         text.push(' ');
      }
      text.push_str(&piece);
   }
   if text.is_empty() {
      let stickers = message.list("sticker_items");
      if let Some(name) = stickers.first().and_then(|sticker| sticker.word("name")) {
         text = format!("[sticker: {name}]");
      } else if message
         .at("embeds")
         .is_some_and(|list| !list.items().is_empty())
      {
         text = "[embed]".to_owned();
      } else {
         return None;
      }
   }
   let reply = message
      .at("referenced_message")
      .filter(|reference| reference.sort() == Kind::Object)
      .map(|reference| format!(" (replying to {})", names::author(&reference)))
      .unwrap_or_default();
   Some((
      at,
      format!(
         "[{}] {}{reply}: {}",
         clock::time(at),
         names::author(message),
         text
      ),
   ))
}

fn transcript(messages: &[Tree], options: &Options) -> (String, usize) {
   let mut out = Vec::new();
   let mut day = None;
   let mut count = 0;
   for message in messages {
      let Some((at, line)) = line_for(message, options) else {
         continue;
      };
      let today = clock::day(at);
      if options.dates && day != Some(today) {
         if day.is_some() {
            out.push(String::new());
         }
         out.push(format!("- {} -", clock::long_date(at)));
         day = Some(today);
      }
      out.push(line);
      count += 1;
   }
   (out.join("\n"), count)
}

async fn run(child: u32, message: &Message) {
   let (Some(id), Some(channel)) = (message.id("id"), message.channel()) else {
      screen::toast("This message can't be copied yet");
      return;
   };
   if BUSY.replace(true) {
      screen::toast("Still copying, one moment");
      return;
   }
   let Some(this) = message.copy() else {
      BUSY.set(false);
      screen::toast("This message can't be copied yet");
      return;
   };
   let result = if child == BEFORE_HERE {
      let earlier = history::before(channel, id, BEFORE_COUNT).await;
      earlier.map(|mut all| {
         all.push(this);
         all
      })
   } else {
      let later = history::after(channel, id, MOST_AFTER).await;
      later.map(|mut all| {
         all.insert(0, this);
         all
      })
   };
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         screen::toast(failure.sentence());
         return;
      },
   };
   let capped = child == FROM_HERE && messages.len() > MOST_AFTER;
   let (text, count) = transcript(&messages, &Options::load());
   if count == 0 {
      screen::toast("There was nothing to copy");
      return;
   }
   screen::copy(&text);
   if capped {
      screen::toast(&format!(
         "Copied {count} messages, the most it copies at once"
      ));
   } else if count == 1 {
      screen::toast("Copied 1 message");
   } else {
      screen::toast(&format!("Copied {count} messages"));
   }
}

struct CopyTranscript;

#[velacord_sdk::plugin(
   options: Options,
   description: "Copies a stretch of a conversation as readable text with names and times, from the message menu",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CopyTranscript {
   async fn start() -> Result<(), String> {
      menus::keep(
         ACTION,
         Menu::Message,
         Row::new("Copy conversation", "Transcript").with(vec![
            Choice::new("From here to the newest message"),
            Choice::new("This and the 50 messages before it"),
         ]),
      )?;
      Ok(())
   }

   async fn message_chosen(_tag: u32, child: Option<u32>, message: &Message) {
      run(child.unwrap_or(FROM_HERE), message).await;
   }
}
