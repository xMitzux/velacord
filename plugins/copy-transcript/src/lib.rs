mod clock;
mod history;

use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Tree,
   app,
   data::Kind,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   rest,
   screen,
};

const PLUGIN: &str = "copy-transcript";
const ACTION: u32 = 1;
const FROM_HERE: u32 = 0;
const BEFORE_HERE: u32 = 1;
const MOST_AFTER: usize = 300;
const BEFORE_COUNT: usize = 50;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "fileLinks",
      title = "Include links to files",
      about = "Adds the link of each picture or file after its name",
      usual = false
   )]
   file_links: bool,
   #[option(
      key = "dates",
      title = "Add a line for each new day",
      about = "Writes the date above the first message of every day",
      usual = true
   )]
   dates:      bool,
}

thread_local! {
   static ACTION_ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn child(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   None,
      danger: false,
   }
}

fn line_for(message: &Tree, options: &Options) -> Option<(u64, String)> {
   let id = history::message_id(message)?;
   let at = clock::snowflake_ms(id);
   let mut text = message.text("content").unwrap_or_default();
   for attachment in message.list("attachments") {
      let name = history::text_of(&attachment, "filename").unwrap_or_else(|| "file".to_owned());
      let piece = match history::text_of(&attachment, "url") {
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
      if let Some(name) = stickers
         .first()
         .and_then(|sticker| history::text_of(sticker, "name"))
      {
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
      .map(|reference| format!(" (replying to {})", history::author_name(&reference)))
      .unwrap_or_default();
   Some((
      at,
      format!(
         "[{}] {}{reply}: {}",
         clock::time(at),
         history::author_name(message),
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
      let today = clock::day_key(at);
      if options.dates && day != Some(today) {
         if day.is_some() {
            out.push(String::new());
         }
         out.push(format!("- {} -", clock::date(at)));
         day = Some(today);
      }
      out.push(line);
      count += 1;
   }
   (out.join("\n"), count)
}

async fn before(channel: u64, id: u64) -> Result<Vec<Tree>, history::Failure> {
   let response = rest::get(format!(
      "/channels/{channel}/messages?before={id}&limit={BEFORE_COUNT}"
   ))
   .await
   .map_err(|err| {
      app::warn(&format!("{PLUGIN}: reading: {err:?}"));
      history::Failure::Offline
   })?;
   if !(200..300).contains(&response.status) {
      app::warn(&format!("{PLUGIN}: HTTP {}", response.status));
      return Err(if matches!(response.status, 401 | 403 | 404) {
         history::Failure::NoAccess
      } else {
         history::Failure::Offline
      });
   }
   let mut list = response
      .body
      .tree()
      .filter(|list| list.sort() == Kind::List)
      .map(|list| list.items())
      .unwrap_or_default();
   list.sort_by_key(|message| history::message_id(message).unwrap_or(0));
   Ok(list)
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
      before(channel, id).await.map(|mut list| {
         list.push(this);
         list
      })
   } else {
      history::after(PLUGIN, channel, id, MOST_AFTER)
         .await
         .map(|list| {
            let mut all = vec![this];
            all.extend(list);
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
      let action = menus::add(ACTION, Menu::Message, &Row {
         face:       Choice {
            label:  "Copy conversation".to_owned(),
            icon:   Some(Icon::Named("Transcript".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   vec![
            child("From here to the newest message"),
            child("This and the 50 messages before it"),
         ],
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION_ROW.set(Some(action));
      Ok(())
   }

   async fn message_chosen(_tag: u32, child: Option<u32>, message: &Message) {
      run(child.unwrap_or(FROM_HERE), message).await;
   }
}
