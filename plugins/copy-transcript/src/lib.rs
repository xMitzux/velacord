mod clock;
mod history;

use std::cell::RefCell;

use velacord::plugin::{
   discord::get,
   entities::Message,
   json::{
      Kind,
      Value,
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
      toast,
   },
};

const PLUGIN: &str = "copy-transcript";
const ACTION: u32 = 1;
const FROM_HERE: u32 = 0;
const BEFORE_HERE: u32 = 1;
const MOST_AFTER: usize = 300;
const BEFORE_COUNT: usize = 50;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "fileLinks",
      title = "Include links to files",
      description = "Adds the link of each picture or file after its name",
      default = false
   )]
   file_links: bool,
   #[setting(
      key = "dates",
      title = "Add a line for each new day",
      description = "Writes the date above the first message of every day",
      default = true
   )]
   dates:      bool,
}

thread_local! {
   static ACTION_ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn child(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   None,
      danger: false,
   }
}

fn line_for(message: &Value, options: &Options) -> Option<(u64, String)> {
   let id = history::message_id(message)?;
   let at = clock::snowflake_ms(id);
   let mut text = message.get("content").and_then(|content| content.text()).unwrap_or_default();
   for attachment in message.get("attachments").map(|list| list.items()).unwrap_or_default() {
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
      let stickers = message.get("sticker_items").map(|list| list.items()).unwrap_or_default();
      if let Some(name) = stickers.first().and_then(|sticker| history::text_of(sticker, "name")) {
         text = format!("[sticker: {name}]");
      } else if message.get("embeds").is_some_and(|list| !list.items().is_empty()) {
         text = "[embed]".to_owned();
      } else {
         return None;
      }
   }
   let reply = message
      .get("referenced_message")
      .filter(|reference| reference.kind() == Kind::Object)
      .map(|reference| format!(" (replying to {})", history::author_name(&reference)))
      .unwrap_or_default();
   Some((at, format!("[{}] {}{reply}: {}", clock::time(at), history::author_name(message), text)))
}

fn transcript(messages: &[Value], options: &Options) -> (String, usize) {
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

async fn before(channel: u64, id: u64) -> Result<Vec<Value>, history::Failure> {
   let response = get(format!("/channels/{channel}/messages?before={id}&limit={BEFORE_COUNT}"))
      .await
      .map_err(|err| {
         write(Level::Warn, &format!("{PLUGIN}: reading: {err:?}"));
         history::Failure::Offline
      })?;
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("{PLUGIN}: HTTP {}", response.status));
      return Err(if matches!(response.status, 401 | 403 | 404) {
         history::Failure::NoAccess
      } else {
         history::Failure::Offline
      });
   }
   let mut list = Value::parse(&response.body)
      .filter(|list| list.kind() == Kind::Array)
      .map(|list| list.items())
      .unwrap_or_default();
   list.sort_by_key(|message| history::message_id(message).unwrap_or(0));
   Ok(list)
}

async fn run(child: u32, message: &Message) {
   let (Some(id), Some(channel)) = (message.id(), message.channel()) else {
      toast("This message can't be copied yet");
      return;
   };
   if BUSY.replace(true) {
      toast("Still copying, one moment");
      return;
   }
   let this = message.json();
   let result = if child == BEFORE_HERE {
      before(channel, id).await.map(|mut list| {
         list.push(this);
         list
      })
   } else {
      history::after(PLUGIN, channel, id, MOST_AFTER).await.map(|list| {
         let mut all = vec![this];
         all.extend(list);
         all
      })
   };
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         toast(failure.sentence());
         return;
      },
   };
   let capped = child == FROM_HERE && messages.len() > MOST_AFTER;
   let (text, count) = transcript(&messages, &Options::load());
   if count == 0 {
      toast("There was nothing to copy");
      return;
   }
   copy(&text);
   if capped {
      toast(&format!("Copied {count} messages, the most it copies at once"));
   } else if count == 1 {
      toast("Copied 1 message");
   } else {
      toast(&format!("Copied {count} messages"));
   }
}

struct CopyTranscript;

#[velacord_sdk::plugin(
   grants: [discord_read],
   settings: Options,
   description: "Copies a stretch of a conversation as readable text with names and times, from the message menu",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CopyTranscript {
   async fn init() -> Result<(), String> {
      let action = add_message_action(ACTION, &MessageAction {
         row:         Choice {
            label:  "Copy conversation".to_owned(),
            icon:   Some(Icon::Mana("Transcript".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    vec![
            child("From here to the newest message"),
            child("This and the 50 messages before it"),
         ],
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION_ROW.set(Some(action));
      Ok(())
   }

   async fn message_action(_tag: u32, child: Option<u32>, message: &Message) {
      run(child.unwrap_or(FROM_HERE), message).await;
   }
}
