mod cache;

use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   discord::get,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   storage,
   types::Place,
   ui::notify,
};
use velacord_sdk::Event;

const LOG: &str = "log";
const MOST_KEPT: usize = 100;
const PHONE_TAIL: usize = 9;
const SHORTEST_WORD: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Me,
   List,
   Load,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "account",
      title = "My email and phone number",
      description = "Watch for the email address and phone number of your Discord account. They are read from Discord and never leave your device",
      default = true
   )]
   account: bool,
   #[setting(
      key = "token",
      title = "My login token",
      description = "Watch for anything that looks like a login token of your account",
      default = true
   )]
   token:   bool,
   #[setting(
      key = "words",
      title = "Other private details",
      description = "One per line, like your real name, street, school or workplace. At least 4 letters each",
      default = "",
      multiline
   )]
   words:   String,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Entry {
   author:  u64,
   name:    String,
   what:    String,
   link:    String,
   at:      u64,
}

#[derive(Default)]
struct Mine {
   email:  Option<String>,
   phone:  Option<String>,
   prefix: Option<String>,
}

#[derive(Default)]
struct State {
   mine:    Mine,
   hooks:   Vec<Subscription>,
   command: Option<Command>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn base64(text: &str) -> String {
   const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
   let bytes = text.as_bytes();
   let mut out = String::new();
   for chunk in bytes.chunks(3) {
      let a = u32::from(chunk[0]);
      let b = u32::from(*chunk.get(1).unwrap_or(&0));
      let c = u32::from(*chunk.get(2).unwrap_or(&0));
      let joined = (a << 16) | (b << 8) | c;
      let count = chunk.len() + 1;
      for at in 0..count {
         let index = (joined >> (18 - 6 * at)) & 63;
         out.push(char::from(SET[index as usize]));
      }
   }
   out
}

async fn load_mine() {
   let prefix = current_user().map(|me| base64(&me.to_string()));
   let mut mine = Mine {
      prefix,
      ..Mine::default()
   };
   if let Ok(response) = get("/users/@me".to_owned()).await
      && response.status == 200
      && let Some(me) = Value::parse(&response.body)
   {
      mine.email = me.get("email").and_then(|email| email.text()).map(|email| email.to_lowercase()).filter(|email| email.contains('@'));
      mine.phone = me
         .get("phone")
         .and_then(|phone| phone.text())
         .map(|phone| phone.chars().filter(char::is_ascii_digit).collect::<String>())
         .filter(|digits| digits.len() >= PHONE_TAIL);
   }
   STATE.with_borrow_mut(|state| state.mine = mine);
}

fn digit_runs(text: &str) -> Vec<String> {
   let mut runs = Vec::new();
   let mut current = String::new();
   let mut gap = 0;
   for letter in text.chars() {
      if letter.is_ascii_digit() {
         current.push(letter);
         gap = 0;
      } else if matches!(letter, ' ' | '-' | '/' | '.' | '(' | ')' | '+') && !current.is_empty() && gap == 0 {
         gap += 1;
      } else {
         if !current.is_empty() {
            runs.push(std::mem::take(&mut current));
         }
         gap = 0;
      }
   }
   if !current.is_empty() {
      runs.push(current);
   }
   runs
}

fn findings(content: &str, options: &Options) -> Vec<&'static str> {
   let lower = content.to_lowercase();
   let mut found = Vec::new();
   STATE.with_borrow(|state| {
      let mine = &state.mine;
      if options.account {
         if mine.email.as_ref().is_some_and(|email| lower.contains(email.as_str())) {
            found.push("email address");
         }
         if let Some(phone) = &mine.phone {
            let tail = &phone[phone.len() - PHONE_TAIL..];
            if digit_runs(content).iter().any(|run| run.contains(tail)) {
               found.push("phone number");
            }
         }
      }
      if options.token
         && let Some(prefix) = &mine.prefix
      {
         let cut = prefix.trim_end_matches('=');
         if content.split(|letter: char| letter.is_whitespace() || letter == '"' || letter == '\'' || letter == '`').any(|token| {
            token.starts_with(cut) && token.matches('.').count() == 2 && token.len() > 50
         }) {
            found.push("login token");
         }
      }
   });
   let personal = options
      .words
      .lines()
      .map(|word| word.trim().to_lowercase())
      .filter(|word| word.chars().count() >= SHORTEST_WORD)
      .any(|word| lower.contains(&word));
   if personal {
      found.push("private details");
   }
   found
}

fn load_log() -> Vec<Entry> {
   storage::get(LOG).and_then(|text| Vec::<Entry>::parse(&text)).unwrap_or_default()
}

fn add_log(entry: Entry) {
   let mut log = load_log();
   if log.iter().any(|old| old.link == entry.link) {
      return;
   }
   log.push(entry);
   if log.len() > MOST_KEPT {
      let extra = log.len() - MOST_KEPT;
      log.drain(..extra);
   }
   if let Err(err) = storage::set(LOG, &log.to_json()) {
      write(Level::Warn, &format!("dox-alert: saving: {}", err.name()));
   }
}

fn join(found: &[&str]) -> String {
   match found {
      [] => String::new(),
      [one] => (*one).to_owned(),
      [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
   }
}

async fn check(json: &Value) {
   let options = Options::load();
   let Some(author) = json.get("author") else {
      return;
   };
   let Some(author_id) = author.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   if Some(author_id) == current_user() {
      return;
   }
   let Some(content) = json.get("content").and_then(|content| content.text()) else {
      return;
   };
   let found = findings(&content, &options);
   if found.is_empty() {
      return;
   }
   let guild = json.get("guild_id").filter(|guild| guild.kind() != JsonKind::Null).and_then(|guild| guild.unsigned());
   let channel = json.get("channel_id").and_then(|id| id.unsigned()).unwrap_or(0);
   let message = json.get("id").and_then(|id| id.unsigned()).unwrap_or(0);
   let link = format!(
      "https://discord.com/channels/{}/{channel}/{message}",
      guild.map_or_else(|| "@me".to_owned(), |guild| guild.to_string())
   );
   let name = ["global_name", "username"]
      .into_iter()
      .find_map(|key| author.get(key)?.text().filter(|name| !name.trim().is_empty()))
      .unwrap_or_else(|| "Someone".to_owned());
   let place = if guild.is_some() { cache::place_label(channel, guild).await } else { "a private chat".to_owned() };
   let what = join(&found);
   add_log(Entry {
      author: author_id,
      name: name.clone(),
      what: what.clone(),
      link,
      at: now(),
   });
   notify(
      "Your private details were posted",
      Some(&format!("{name} posted your {what} in {place}. Use /doxalerts to jump there and report it")),
      true,
   );
}

fn listing() -> String {
   let log = load_log();
   if log.is_empty() {
      return "Nobody posted your private details while Discord was open.".to_owned();
   }
   let mut lines = vec![format!("**Your private details were posted** ({})", log.len())];
   for entry in log.iter().rev().take(20) {
      let hours = now().saturating_sub(entry.at) / 3_600_000;
      let when = if hours < 48 { format!("{hours} h ago") } else { format!("{} days ago", hours / 24) };
      lines.push(format!("<@{}> {} posted your {} {when}: {}", entry.author, entry.name, entry.what, entry.link));
   }
   lines.join("\n")
}

struct DoxAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, discord_read],
   settings: Options,
   description: "Warns you right away when someone posts your phone number, email, login token or other private details you list, anywhere you can read",
   warning: "Reads your email and phone number from Discord to look for them. They are only kept while Discord runs. Saves a list of past alerts, with the name and ID of the poster and a message link, on this PC",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DoxAlert {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Messages, Event::MessageCreate.name()),
         (Hook::Messages, Event::MessageUpdate.name()),
         (Hook::Me, Event::UserUpdate.name()),
      ] {
         match subscribe(hook.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("dox-alert: no {event} events: {}", err.name())),
         }
      }
      let command = match register(Hook::List.into(), "doxalerts", "List where your private details were posted", None) {
         Ok(command) => Some(command),
         Err(err) => {
            write(Level::Info, &format!("dox-alert: no /doxalerts: {}", err.name()));
            None
         },
      };
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
      });
      defer(Hook::Load.into(), 0);
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Messages => check(&payload.json()).await,
         Hook::Me => load_mine().await,
         Hook::List | Hook::Load => {},
      }
   }

   async fn deferred(tag: Hook, _id: u64) {
      if tag != Hook::Load {
         return;
      }
      for _ in 0..10 {
         load_mine().await;
         let ready = STATE.with_borrow(|state| state.mine.prefix.is_some() && (state.mine.email.is_some() || state.mine.phone.is_some()));
         if ready {
            return;
         }
         sleep(30_000).await;
      }
   }

   async fn command(_tag: Hook, _args: String, _place: Place) -> Outcome {
      Outcome::Reply(listing())
   }
}
