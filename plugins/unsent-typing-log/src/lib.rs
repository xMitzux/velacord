use velacord_sdk::{
   ToJson as _,
   build,
};
mod clock;
mod names;
mod page;

use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   Spot,
   Tree,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   data,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   options::{
      self,
      Control,
      OptionRow,
      Switch,
   },
   screen::{
      self,
      Note,
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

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
   #[json(name = "u", usual)]
   user:    u64,
   #[json(name = "n", usual)]
   name:    String,
   #[json(name = "c", usual)]
   channel: u64,
   #[json(name = "w", usual)]
   chat:    String,
   #[json(name = "g", usual)]
   group:   bool,
   #[json(name = "t", usual)]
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
   _hooks:   Vec<Listener>,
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
      let list = log.get_or_insert_with(|| store::load::<Vec<Entry>>(LOG_KEY).unwrap_or_default());
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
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
   if let Err(err) = store::write(LOG_KEY, &json) {
      app::warn(&format!("unsent-typing-log: saving failed: {}", err.name()));
      screen::toast("Couldn't save the typing log");
   }
}

fn load_options() -> Options {
   let wait_ms = match options::read("wait") {
      options::Value::Text(text) => text.parse::<u64>().unwrap_or(60),
      options::Value::Number(number) if number >= 1.0 => number as u64,
      _ => 60,
   } * 1000;
   let notify = match options::read("notify") {
      options::Value::Switch(on) => on,
      _ => false,
   };
   Options { wait_ms, notify }
}

fn define_settings() {
   let choices = [
      ("30", "30 seconds"),
      ("60", "1 minute"),
      ("120", "2 minutes"),
      ("300", "5 minutes"),
   ];
   options::show(&[
      OptionRow {
         key:     "wait".to_owned(),
         title:   "Wait before logging".to_owned(),
         about:   Some(
            "How long after they stop typing without sending before it counts".to_owned(),
         ),
         control: Control::Choice(options::Choice {
            offers: choices
               .iter()
               .map(|&(value, label)| {
                  options::Offer {
                     value: value.to_owned(),
                     label: label.to_owned(),
                  }
               })
               .collect(),
            usual:  "60".to_owned(),
         }),
      },
      OptionRow {
         key:     "notify".to_owned(),
         title:   "Notify me".to_owned(),
         about:   Some(
            "Send a notification each time someone typed to you but didn't send".to_owned(),
         ),
         control: Control::Switch(Switch {
            on:    false,
            holds: None,
         }),
      },
      OptionRow {
         key:     "open".to_owned(),
         title:   "Open the typing log".to_owned(),
         about:   Some(
            "See who typed to you in DMs but didn't send anything. You can also type /unsenttyping"
               .to_owned(),
         ),
         control: Control::Button(None),
      },
   ]);
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   value?.as_id()
}

fn in_server(json: &Tree) -> bool {
   json
      .at("guild_id")
      .is_some_and(|guild| guild.sort() != data::Kind::Nothing)
}

fn on_typing(json: &Tree) {
   if in_server(json) {
      return;
   }
   let (Some(user), Some(channel)) = (id_of(json.at("user_id")), id_of(json.at("channel_id")))
   else {
      return;
   };
   if Some(user) == app::me() {
      return;
   }
   let at = app::clock();
   PENDING.with_borrow_mut(|pending| {
      match pending
         .iter_mut()
         .find(|known| known.channel == channel && known.user == user)
      {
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
      app::later(HOOK_WATCH, 0);
   }
}

fn on_message(json: &Tree) {
   if in_server(json) {
      return;
   }
   let (Some(author), Some(channel)) = (
      json.at("author").and_then(|author| id_of(author.at("id"))),
      id_of(json.at("channel_id")),
   ) else {
      return;
   };
   PENDING.with_borrow_mut(|pending| {
      pending.retain(|known| !(known.channel == channel && known.user == author))
   });
}

fn chat_words(entry: &Entry) -> String {
   if entry.group {
      format!("In {}", entry.chat)
   } else {
      "In your DM".to_owned()
   }
}

async fn record(expired: Pending) {
   let me = app::me();
   let name = names::user_name(expired.user)
      .await
      .unwrap_or_else(|| "Someone".to_owned());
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
      screen::notify(&Note::new(
         &format!("{} typed but didn't send", entry.name),
         &format!(
            "{}, started typing at {}",
            chat_words(&entry),
            clock::time(entry.at)
         ),
      ));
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
      app::sleep(CHECK_EVERY_MS).await;
      let wait_ms = OPTIONS.get().wait_ms;
      let at = app::clock();
      let expired = PENDING.with_borrow_mut(|pending| {
         let (gone, kept): (Vec<_>, Vec<_>) = pending
            .iter()
            .copied()
            .partition(|known| at.saturating_sub(known.last) >= wait_ms);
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
   let column = build::column(0, Gap::Medium)?;
   let wait = OPTIONS.get().wait_ms / 1000;
   let wait_words = if wait >= 60 {
      page::plural(wait / 60, "minute", "minutes")
   } else {
      page::plural(wait, "second", "seconds")
   };
   let list = entries();
   let (logged, people, today) = with_log(|log| {
      let mut users = log.iter().map(|entry| entry.user).collect::<Vec<_>>();
      users.sort_unstable();
      users.dedup();
      let this_day = clock::day(app::clock());
      let today = log
         .iter()
         .filter(|entry| clock::day(entry.at) == this_day)
         .count();
      (log.len(), users.len(), today)
   });
   let tiles = build::row(0, Gap::Small)?;
   let count = |value: usize| {
      if value == 0 {
         "\u{2014}".to_owned()
      } else {
         value.to_string()
      }
   };
   build::add(
      &tiles,
      build::stat(
         "Logged",
         &count(logged),
         Some("typed but sent nothing"),
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat("Today", &count(today), None, Some(BLUE)),
   );
   build::add(
      &tiles,
      build::stat("People", &count(people), None, Some(GOLD)),
   );
   build::add(
      &tiles,
      build::stat(
         "Wait time",
         &wait_words,
         Some("of silence before it counts"),
         None,
      ),
   );
   column.put(&tiles, None);
   let card = build::card(Some("Recent"), Some(VIOLET))?;
   build::add(
      &card,
      build::text(
         &format!(
            "People who started typing to you in a DM or group DM and then sent nothing for {wait_words}. Logged while Discord is open."
         ),
         Lettering::Quiet,
      ),
   );
   if list.is_empty() {
      build::add(
         &card,
         build::text("No unsent typing yet.", Lettering::Normal),
      );
   }
   for entry in &list {
      build::add(&card, build::line());
      let line = build::column(0, Gap::Tiny)?;
      build::add(&line, build::text(&entry.name, Lettering::Label));
      build::add(
         &line,
         build::text(
            &format!("{} \u{b7} {}", chat_words(entry), clock::stamp(entry.at)),
            Lettering::Quiet,
         ),
      );
      card.put(&line, None);
   }
   column.put(&card, None);
   let actions = build::row(0, Gap::Small)?;
   build::add(
      &actions,
      build::button(COPY_TEXT, "Copy as text", ButtonLook::Second),
   );
   build::add(
      &actions,
      build::button(CLEAR, "Clear the log", ButtonLook::Danger),
   );
   column.put(&actions, None);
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
      None => screen::toast("Couldn't open the typing log"),
   }
}

fn as_text() -> String {
   let list = entries();
   if list.is_empty() {
      return String::new();
   }
   list
      .iter()
      .map(|entry| {
         format!(
            "{}: {}, {}",
            entry.name,
            chat_words(entry),
            clock::stamp(entry.at)
         )
      })
      .collect::<Vec<_>>()
      .join("\n")
}

async fn clear() {
   if !page::confirm(
      "Clear the typing log?",
      "This deletes every entry in the log.",
      "Clear",
   )
   .await
   {
      screen::toast("Nothing was deleted");
      return;
   }
   with_log(Vec::clear);
   save_now();
   refresh_page();
   screen::toast("Typing log cleared");
}

struct UnsentTypingLog;

#[velacord_sdk::plugin(
   description: "Keeps a list of people who started typing to you in a DM but didn't send anything",
   warning: "Saves who typed to you in DMs without sending, on this PC",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for UnsentTypingLog {
   async fn start() -> Result<(), String> {
      define_settings();
      OPTIONS.set(load_options());
      let all = Only::ALL;
      let typing = events::listen(HOOK_TYPING, events::Event::TypingStart, all)?;
      let messages = events::listen(HOOK_MESSAGE, events::Event::MessageCreate, all)?;
      let command = commands::add(
         COMMAND,
         "unsenttyping",
         "Shows who typed to you in DMs but didn't send",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("unsent-typing-log: no /unsenttyping: {err:?}")))
      .ok();
      HELD.set(Some(Held {
         _hooks:   vec![typing, messages],
         _command: command,
      }));
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      let json = payload;
      if tag == HOOK_TYPING {
         on_typing(&json);
      } else {
         on_message(&json);
      }
   }

   async fn later(tag: u32, _id: u64) {
      match tag {
         HOOK_WATCH => watch().await,
         HOOK_SAVE => {
            app::sleep(SAVE_DELAY_MS).await;
            SAVING.set(false);
            save_now();
         },
         _ => {},
      }
   }

   async fn changed(_key: String, _value: options::Value) {
      OPTIONS.set(load_options());
      refresh_page();
   }

   async fn pressed(key: String) {
      if key == "open" {
         open_log();
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open_log();
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (COPY_TEXT, Touch::Pressed) => {
            let text = as_text();
            if text.is_empty() {
               screen::toast("There is nothing to copy yet");
            } else {
               screen::copy(&text);
               screen::toast("Copied the typing log");
            }
         },
         (CLEAR, Touch::Pressed) => clear().await,
         _ => {},
      }
   }
}
