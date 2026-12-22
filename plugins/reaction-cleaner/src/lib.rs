mod cache;

use std::cell::{
   Cell,
   RefCell,
};

use velacord::plugin::{
   commands::{
      Argument,
      Command,
      Outcome,
      Parameter,
      ParameterKind,
      Value as CommandValue,
      declare,
   },
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   host::{
      defer,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   types::Place,
   ui::notify,
};

const DEFAULT_MESSAGES: i64 = 200;
const MOST_MESSAGES: i64 = 2000;
const PAGE: i64 = 100;
const PAUSE_MS: u32 = 400;
const MOST_RETRIES: u32 = 5;
const MOST_FAILS_IN_A_ROW: u32 = 5;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Clean,
   Run,
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static BUSY: Cell<bool> = const { Cell::new(false) };
   static STOPPING: Cell<bool> = const { Cell::new(false) };
   static WANTED: Cell<i64> = const { Cell::new(DEFAULT_MESSAGES) };
}

fn encode(text: &str) -> String {
   let mut out = String::with_capacity(text.len() * 3);
   for byte in text.bytes() {
      if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
         out.push(char::from(byte));
      } else {
         out.push_str(&format!("%{byte:02X}"));
      }
   }
   out
}

fn emoji_key(emoji: &Value) -> Option<String> {
   let name = emoji.get("name").and_then(|name| name.text()).unwrap_or_default();
   match emoji.get("id").and_then(|id| id.unsigned()) {
      Some(id) => Some(format!("{}:{id}", encode(if name.is_empty() { "_" } else { &name }))),
      None if !name.is_empty() => Some(encode(&name)),
      None => None,
   }
}

fn own_reactions(reaction: &Value) -> Vec<String> {
   let Some(emoji) = reaction.get("emoji").as_ref().and_then(emoji_key) else {
      return Vec::new();
   };
   let mine = |key: &str| reaction.get(key).and_then(|mine| mine.boolean()) == Some(true);
   let normal = mine("me").then(|| emoji.clone());
   let burst = mine("me_burst").then(|| format!("{emoji}/1"));
   normal.into_iter().chain(burst).collect()
}

fn retry_after(body: &str) -> u32 {
   let seconds = Value::parse(body).and_then(|answer| answer.get("retry_after")?.number()).unwrap_or(1.0);
   let ms = (seconds.clamp(0.2, 60.0) * 1000.0).ceil();
   format!("{ms:.0}").parse().unwrap_or(1000)
}

async fn remove(channel: u64, message: u64, reaction: &str) -> bool {
   for _ in 0..MOST_RETRIES {
      let request = Write {
         method: WriteMethod::Delete,
         path:   format!("/channels/{channel}/messages/{message}/reactions/{reaction}/@me"),
         body:   None,
      };
      match send(request).await {
         Ok(response) if response.status == 429 => sleep(retry_after(&response.body)).await,
         Ok(response) => return response.status < 300,
         Err(err) => {
            write(Level::Info, &format!("reaction-cleaner: {err:?}"));
            return false;
         },
      }
   }
   false
}

async fn page(channel: u64, before: Option<u64>) -> Option<Vec<Value>> {
   let mut path = format!("/channels/{channel}/messages?limit={PAGE}");
   if let Some(before) = before {
      path.push_str(&format!("&before={before}"));
   }
   for _ in 0..MOST_RETRIES {
      let response = get(path.clone()).await.ok()?;
      if response.status == 429 {
         sleep(retry_after(&response.body)).await;
         continue;
      }
      if response.status != 200 {
         return None;
      }
      return Value::parse(&response.body).map(|list| list.items());
   }
   None
}

async fn clean(channel: u64, wanted: i64) -> (u64, u64, bool) {
   let mut looked = 0;
   let mut removed = 0;
   let mut failed = 0;
   let mut fails_in_a_row = 0;
   let mut before = None;
   while looked < wanted && !STOPPING.get() {
      let Some(messages) = page(channel, before).await else {
         return (removed, failed, looked == 0);
      };
      if messages.is_empty() {
         break;
      }
      for message in &messages {
         looked += 1;
         let Some(id) = message.get("id").and_then(|id| id.unsigned()) else {
            continue;
         };
         before = Some(id);
         for reaction in message.get("reactions").map(|list| list.items()).unwrap_or_default() {
            if STOPPING.get() || fails_in_a_row >= MOST_FAILS_IN_A_ROW {
               return (removed, failed, false);
            }
            for mine in own_reactions(&reaction) {
               if remove(channel, id, &mine).await {
                  removed += 1;
                  fails_in_a_row = 0;
               } else {
                  failed += 1;
                  fails_in_a_row += 1;
               }
               sleep(PAUSE_MS).await;
            }
         }
         if looked >= wanted {
            break;
         }
      }
      if i64::try_from(messages.len()).unwrap_or(0) < PAGE {
         break;
      }
      sleep(PAUSE_MS).await;
   }
   (removed, failed, false)
}

fn wanted_from(given: &[Argument]) -> i64 {
   given
      .iter()
      .find_map(|argument| match (&argument.value, argument.name.as_str()) {
         (CommandValue::Integer(value), "messages") => Some(*value),
         (CommandValue::Text(value), "messages") => value.trim().parse().ok(),
         _ => None,
      })
      .unwrap_or(DEFAULT_MESSAGES)
      .clamp(1, MOST_MESSAGES)
}

struct ReactionCleaner;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, discord_write],
   description: "Takes back your reactions on the newest 200 messages of the chat you have open with /reactioncleanup (up to 2000 if you ask), so they don't show where you have been reading",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReactionCleaner {
   async fn init() -> Result<(), String> {
      let command = declare(Hook::Clean.into(), "reactioncleanup", "Remove your reactions from recent messages in this chat", None, &[Parameter {
         name:        "messages".to_owned(),
         description: "How many of the newest messages to look through, 200 if empty".to_owned(),
         kind:        ParameterKind::Integer,
         required:    false,
      }])
      .map_err(|err| format!("{err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn command_with(_tag: Hook, given: Vec<Argument>, place: Place) -> Outcome {
      let Some(channel) = place.channel else {
         return Outcome::Reply("Open a chat first, then run this again.".to_owned());
      };
      if BUSY.get() {
         STOPPING.set(true);
         return Outcome::Reply("Stopping the cleanup that is still running.".to_owned());
      }
      let wanted = wanted_from(&given);
      BUSY.set(true);
      STOPPING.set(false);
      WANTED.set(wanted);
      defer(Hook::Run.into(), channel);
      Outcome::Reply(format!(
         "Looking through the newest {wanted} messages for your reactions. You can keep using Discord, a notification tells you when it is done. Run the command again to stop early."
      ))
   }

   async fn deferred(tag: Hook, channel: u64) {
      if tag != Hook::Run {
         return;
      }
      let (removed, failed, unreadable) = clean(channel, WANTED.get()).await;
      BUSY.set(false);
      let stopped = STOPPING.replace(false);
      let info = cache::channel_info(channel).await;
      let place = if info.guild.is_some() { cache::place_label(channel, None).await } else { "this chat".to_owned() };
      let body = if unreadable {
         "Couldn't read the messages in this chat. Please try again in a moment.".to_owned()
      } else if stopped {
         format!("Stopped. Removed {removed} of your reactions in {place} before that.")
      } else if removed == 0 && failed == 0 {
         format!("You had no reactions in the newest messages of {place}.")
      } else if failed == 0 {
         format!("Removed {removed} of your reactions in {place}.")
      } else {
         format!("Removed {removed} of your reactions in {place}. {failed} could not be removed, try again later.")
      };
      notify("Reaction cleanup", Some(&body), false);
   }
}
