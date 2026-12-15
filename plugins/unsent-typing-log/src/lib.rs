mod clock;
mod kit;
mod names;
mod page;

use std::cell::{
   Cell as Flag,
   RefCell,
};

use exports::velacord::plugin::{
   commands_handler::Outcome,
   ui_handler::Event,
};
use velacord::plugin::{
   commands::{
      Command,
      register,
   },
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
   settings::{
      Choice as SettingChoice,
      Kind,
      Select as SettingSelect,
      Spec,
      SwitchSpec,
      Value as SettingValue,
      define,
      get,
   },
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Node,
      Space,
      TextStyle,
      copy,
      notify,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

use crate::page::Page;

const LOG_KEY: &str = "log";
const VIOLET: u32 = 0x7C5CF6;
const BLUE: u32 = 0x5B8DEF;
const GOLD: u32 = 0xF6C453;
const LOG_LIMIT: usize = 500;
const PENDING_LIMIT: usize = 200;
const SHOWN: usize = 100;
const CHECK_EVERY_MS: u32 = 5000;
const SAVE_DELAY_MS: u32 = 5000;

const HOOK_TYPING: u32 = 1;
const HOOK_MESSAGE: u32 = 2;
const HOOK_WATCH: u32 = 3;
const HOOK_SAVE: u32 = 4;
const COMMAND: u32 = 5;
const PAGE_ROOT: u32 = 10;
const COPY_TEXT: u32 = 11;
const CLEAR: u32 = 12;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Entry {
   #[json(rename = "u", default)]
   user:    u64,
   #[json(rename = "n", default)]
   name:    String,
   #[json(rename = "c", default)]
   channel: u64,
   #[json(rename = "w", default)]
   chat:    String,
   #[json(rename = "g", default)]
   group:   bool,
   #[json(rename = "t", default)]
   at:      u64,
}

#[derive(Clone, Copy)]
struct Pending {
   channel: u64,
   user:    u64,
   first:   u64,
   last:    u64,
}

#[derive(Clone, Copy)]
struct Options {
   wait_ms: u64,
   notify:  bool,
}

struct Held {
   _hooks:   Vec<Subscription>,
   _command: Option<Command>,
}

thread_local! {
   static LOG: RefCell<Option<Vec<Entry>>> = const { RefCell::new(None) };
   static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
   static OPTIONS: Flag<Options> = const { Flag::new(Options { wait_ms: 60_000, notify: false }) };
   static WATCHING: Flag<bool> = const { Flag::new(false) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

fn with_log<R>(work: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
   LOG.with_borrow_mut(|log| {
      let list = log.get_or_insert_with(|| {
         storage::get(LOG_KEY)
            .and_then(|text| Vec::<Entry>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = with_log(|log| {
      if log.len() > LOG_LIMIT {
         let extra = log.len() - LOG_LIMIT;
         log.drain(..extra);
      }
      log.to_json()
   });
   if let Err(err) = storage::set(LOG_KEY, &json) {
      write(Level::Warn, &format!("unsent-typing-log: saving failed: {}", err.name()));
      toast("Couldn't save the typing log");
   }
}

fn load_options() -> Options {
   let wait_ms = match get("wait") {
      SettingValue::Text(text) => text.parse::<u64>().unwrap_or(60),
      SettingValue::Number(number) if number >= 1.0 => number as u64,
      _ => 60,
   } * 1000;
   let notify = match get("notify") {
      SettingValue::Switch(on) => on,
      _ => false,
   };
   Options {
      wait_ms,
      notify,
   }
}

fn define_settings() {
   let choices = [("30", "30 seconds"), ("60", "1 minute"), ("120", "2 minutes"), ("300", "5 minutes")];
   define(&[
      Spec {
         key:         "wait".to_owned(),
         title:       "Wait before logging".to_owned(),
         description: Some("How long after they stop typing without sending before it counts".to_owned()),
         kind:        Kind::Select(SettingSelect {
            options: choices
               .iter()
               .map(|&(value, label)| {
                  SettingChoice {
                     value: value.to_owned(),
                     label: label.to_owned(),
                  }
               })
               .collect(),
            default: "60".to_owned(),
         }),
      },
      Spec {
         key:         "notify".to_owned(),
         title:       "Notify me".to_owned(),
         description: Some("Send a notification each time someone typed to you but didn't send".to_owned()),
         kind:        Kind::Switch(SwitchSpec {
            default: false,
            holds:   None,
         }),
      },
      Spec {
         key:         "open".to_owned(),
         title:       "Open the typing log".to_owned(),
         description: Some("See who typed to you in DMs but didn't send anything. You can also type /unsenttyping".to_owned()),
         kind:        Kind::Button(None),
      },
   ]);
}

fn id_of(value: Option<Value>) -> Option<u64> {
   value?.unsigned()
}

fn in_server(json: &Value) -> bool {
   json.get("guild_id").is_some_and(|guild| guild.kind() != JsonKind::Null)
}

fn on_typing(json: &Value) {
   if in_server(json) {
      return;
   }
   let (Some(user), Some(channel)) = (id_of(json.get("user_id")), id_of(json.get("channel_id"))) else {
      return;
   };
   if Some(user) == current_user() {
      return;
   }
   let at = now();
   PENDING.with_borrow_mut(|pending| {
      match pending.iter_mut().find(|known| known.channel == channel && known.user == user) {
         Some(known) => known.last = at,
         None => {
            if pending.len() >= PENDING_LIMIT {
               pending.remove(0);
            }
            pending.push(Pending {
               channel,
               user,
               first: at,
               last: at,
            });
         },
      }
   });
   if !WATCHING.replace(true) {
      defer(HOOK_WATCH, 0);
   }
}

fn on_message(json: &Value) {
   if in_server(json) {
      return;
   }
   let (Some(author), Some(channel)) = (
      json.get("author").and_then(|author| id_of(author.get("id"))),
      id_of(json.get("channel_id")),
   ) else {
      return;
   };
   PENDING.with_borrow_mut(|pending| pending.retain(|known| !(known.channel == channel && known.user == author)));
}

fn chat_words(entry: &Entry) -> String {
   if entry.group { format!("In {}", entry.chat) } else { "In your DM".to_owned() }
}

async fn record(expired: Pending) {
   let me = current_user();
   let name = names::user_name(expired.user).await.unwrap_or_else(|| "Someone".to_owned());
   let (_, label) = names::chat_label(expired.channel, me).await;
   let group = names::channel_info(expired.channel).await.kind == Some(names::GROUP_DM);
   let entry = Entry {
      user: expired.user,
      name,
      channel: expired.channel,
      chat: label,
      group,
      at: expired.first,
   };
   if OPTIONS.get().notify {
      notify(
         &format!("{} typed but didn't send", entry.name),
         Some(&format!("{}, started typing at {}", chat_words(&entry), clock::time(entry.at))),
         false,
      );
   }
   with_log(|log| {
      log.push(entry);
      if log.len() > LOG_LIMIT {
         let extra = log.len() - LOG_LIMIT;
         log.drain(..extra);
      }
   });
   save_soon();
}

async fn watch() {
   loop {
      sleep(CHECK_EVERY_MS).await;
      let wait_ms = OPTIONS.get().wait_ms;
      let at = now();
      let expired = PENDING.with_borrow_mut(|pending| {
         let (gone, kept): (Vec<_>, Vec<_>) =
            pending.iter().copied().partition(|known| at.saturating_sub(known.last) >= wait_ms);
         *pending = kept;
         gone
      });
      for gone in &expired {
         record(*gone).await;
      }
      if !expired.is_empty() {
         refresh_page();
      }
      if PENDING.with_borrow(Vec::is_empty) {
         WATCHING.set(false);
         return;
      }
   }
}

fn entries() -> Vec<Entry> {
   with_log(|log| log.iter().rev().take(SHOWN).cloned().collect())
}

fn content_node() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let wait = OPTIONS.get().wait_ms / 1000;
   let wait_words =
      if wait >= 60 { page::plural(wait / 60, "minute", "minutes") } else { page::plural(wait, "second", "seconds") };
   let list = entries();
   let (logged, people, today) = with_log(|log| {
      let mut users = log.iter().map(|entry| entry.user).collect::<Vec<_>>();
      users.sort_unstable();
      users.dedup();
      let this_day = clock::day(now());
      let today = log.iter().filter(|entry| clock::day(entry.at) == this_day).count();
      (log.len(), users.len(), today)
   });
   let tiles = kit::row(0, Space::Sm)?;
   let count = |value: usize| if value == 0 { "\u{2014}".to_owned() } else { value.to_string() };
   kit::add(&tiles, kit::stat("Logged", &count(logged), Some("typed but sent nothing"), Some(VIOLET)));
   kit::add(&tiles, kit::stat("Today", &count(today), None, Some(BLUE)));
   kit::add(&tiles, kit::stat("People", &count(people), None, Some(GOLD)));
   kit::add(&tiles, kit::stat("Wait time", &wait_words, Some("of silence before it counts"), None));
   column.insert(&tiles, None);
   let card = kit::card(Some("Recent"), Some(VIOLET))?;
   kit::add(
      &card,
      kit::text(
         &format!(
            "People who started typing to you in a DM or group DM and then sent nothing for {wait_words}. Logged while Discord is open."
         ),
         TextStyle::Muted,
      ),
   );
   if list.is_empty() {
      kit::add(&card, kit::text("No unsent typing yet.", TextStyle::Body));
   }
   for entry in &list {
      kit::add(&card, kit::divider());
      let line = kit::column(0, Space::Xs)?;
      kit::add(&line, kit::text(&entry.name, TextStyle::Label));
      kit::add(&line, kit::text(&format!("{} \u{b7} {}", chat_words(entry), clock::stamp(entry.at)), TextStyle::Muted));
      card.insert(&line, None);
   }
   column.insert(&card, None);
   let actions = kit::row(0, Space::Sm)?;
   kit::add(&actions, kit::button(COPY_TEXT, "Copy as text", ButtonStyle::Secondary));
   kit::add(&actions, kit::button(CLEAR, "Clear the log", ButtonStyle::Danger));
   column.insert(&actions, None);
   Some(column)
}

fn refresh_page() {
   if PAGE.with_borrow(Option::is_none) {
      return;
   }
   let Some(fresh) = content_node() else {
      return;
   };
   PAGE.with_borrow_mut(|page| {
      if let Some(page) = page.as_mut() {
         page.fill(fresh);
      }
   });
}

fn open_log() {
   PAGE.set(None);
   match Page::open("Typed but didn't send", PAGE_ROOT) {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
      },
      None => toast("Couldn't open the typing log"),
   }
}

fn as_text() -> String {
   let list = entries();
   if list.is_empty() {
      return String::new();
   }
   list
      .iter()
      .map(|entry| format!("{}: {}, {}", entry.name, chat_words(entry), clock::stamp(entry.at)))
      .collect::<Vec<_>>()
      .join("\n")
}

async fn clear() {
   if !page::confirm("Clear the typing log?", "This deletes every entry in the log.", "Clear").await {
      toast("Nothing was deleted");
      return;
   }
   with_log(Vec::clear);
   save_now();
   refresh_page();
   toast("Typing log cleared");
}

struct UnsentTypingLog;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Keeps a list of people who started typing to you in a DM but didn't send anything",
   warning: "Saves who typed to you in DMs without sending, on this PC",
   version: "1.1.1",
   author: "Velacord",
)]
impl Plugin for UnsentTypingLog {
   async fn init() -> Result<(), String> {
      define_settings();
      OPTIONS.set(load_options());
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let typing = subscribe(HOOK_TYPING, GatewayEvent::TypingStart.name(), all)?;
      let messages = subscribe(HOOK_MESSAGE, GatewayEvent::MessageCreate.name(), all)?;
      let command = register(COMMAND, "unsenttyping", "Shows who typed to you in DMs but didn't send", None)
         .inspect_err(|err| write(Level::Info, &format!("unsent-typing-log: no /unsenttyping: {err:?}")))
         .ok();
      HELD.set(Some(Held {
         _hooks: vec![typing, messages],
         _command: command,
      }));
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      let json = payload.json();
      if tag == HOOK_TYPING {
         on_typing(&json);
      } else {
         on_message(&json);
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      match tag {
         HOOK_WATCH => watch().await,
         HOOK_SAVE => {
            sleep(SAVE_DELAY_MS).await;
            SAVING.set(false);
            save_now();
         },
         _ => {},
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      OPTIONS.set(load_options());
      refresh_page();
   }

   async fn setting_pressed(key: String) {
      if key == "open" {
         open_log();
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open_log();
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (COPY_TEXT, Event::Press) => {
            let text = as_text();
            if text.is_empty() {
               toast("There is nothing to copy yet");
            } else {
               copy(&text);
               toast("Copied the typing log");
            }
         },
         (CLEAR, Event::Press) => clear().await,
         _ => {},
      }
   }
}
