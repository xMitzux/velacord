mod catch_up;
mod clock;
mod history;
mod keywords;
mod page;
mod places;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use history::{
   History,
   Match,
};
use page::Choices;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   settings::Value as SettingValue,
   ui::{
      copy,
      notify,
      open_url,
      toast,
   },
};
use velacord_sdk::Event;

const LONGEST_SNIPPET: usize = 140;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
   Servers,
   CatchUp,
}

#[derive(Default)]
struct State {
   servers:       HashMap<u64, String>,
   choices:       Option<Choices>,
   history:       History,
   run:           u64,
   subscriptions: Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

struct Found {
   keyword: String,
   text:    String,
   guild:   u64,
   channel: u64,
   message: u64,
   author:  String,
   snippet: String,
}

fn id_in(value: &Value, key: &str) -> Option<u64> {
   value.get(key)?.unsigned()
}

fn text_in(value: &Value, key: &str) -> Option<String> {
   value
      .get(key)?
      .text()
      .filter(|text| !text.trim().is_empty())
}

fn is_true(value: &Value, key: &str) -> bool {
   value.get(key).and_then(|flag| flag.boolean()) == Some(true)
}

fn snippet_of(content: &str) -> String {
   let line = content.split_whitespace().collect::<Vec<_>>().join(" ");
   let mut letters = line.chars();
   let mut snippet = letters.by_ref().take(LONGEST_SNIPPET).collect::<String>();
   if letters.next().is_some() {
      snippet.push('\u{2026}');
   }
   snippet
}

fn unnamed(guild: u64) -> String {
   format!("server {guild}")
}

impl State {
   fn show_settings(&mut self) {
      page::show(&self.servers, self.history.matches());
      self.choices = Some(Choices::read(&self.servers));
   }

   fn watched(&self) -> Vec<u64> {
      let Some(choices) = self.choices.as_ref().filter(|choices| !choices.keywords.list.is_empty()) else {
         return Vec::new();
      };
      self
         .servers
         .keys()
         .copied()
         .filter(|server| choices.watches(*server))
         .collect()
   }

   fn check(&mut self, message: &Value, guild: u64) -> Option<Found> {
      let choices = self.choices.as_ref()?;
      if choices.keywords.list.is_empty() || !choices.watches(guild) {
         return None;
      }
      let content = text_in(message, "content")?;
      let author = message.get("author")?;
      let is_mine = id_in(&author, "id") == current_user();
      let is_automatic = is_true(&author, "bot") || id_in(message, "webhook_id").is_some();
      let id = id_in(message, "id")?;
      if is_mine || is_automatic || self.history.has_seen(id) {
         return None;
      }
      let (keyword, text) = choices.keywords.list.iter().find_map(|keyword| {
         let text = keyword.find(&content, choices.whole_words)?;
         Some((keyword.line.clone(), text))
      })?;
      let channel = id_in(message, "channel_id")?;
      self.history.mark_seen(id);
      Some(Found {
         keyword,
         text,
         guild,
         channel,
         message: id,
         author: text_in(&author, "global_name")
            .or_else(|| text_in(&author, "username"))
            .unwrap_or_else(|| "Somebody".to_owned()),
         snippet: snippet_of(&content),
      })
   }

   fn restart_catch_up(&mut self) {
      self.run += 1;
      let is_wanted = self
         .choices
         .as_ref()
         .is_some_and(|choices| choices.catch_up_after.is_some());
      if is_wanted {
         defer(Hook::CatchUp.into(), self.run);
      }
   }
}

async fn place_of(guild: u64, channel: u64) -> String {
   let known = STATE
      .with_borrow(|state| state.servers.get(&guild).cloned())
      .filter(|name| *name != unnamed(guild));
   let server = match known {
      Some(name) => name,
      None => {
         let name = places::server_name(guild).await;
         if let Some(name) = &name {
            STATE.with_borrow_mut(|state| state.servers.insert(guild, name.clone()));
         }
         name.unwrap_or_else(|| unnamed(guild))
      },
   };
   places::channel_name(channel).await.map_or_else(
      || format!("{server} \u{b7} unknown channel"),
      |channel| format!("{server} \u{b7} #{channel}"),
   )
}

async fn record(found: Found) -> Match {
   let entry = Match {
      at:      clock::time_of(found.message),
      keyword: found.keyword,
      text:    found.text,
      guild:   found.guild.to_string(),
      channel: found.channel.to_string(),
      message: found.message.to_string(),
      place:   place_of(found.guild, found.channel).await,
      author:  found.author,
      snippet: found.snippet,
   };
   STATE.with_borrow_mut(|state| {
      state.history.add(entry.clone());
      state.show_settings();
   });
   entry
}

fn announce(entry: &Match) {
   notify(
      &format!("\u{201c}{}\u{201d} in {}", entry.text, entry.place),
      Some(&format!("{}: {}", entry.author, entry.snippet)),
      false,
   );
}

fn open(entry: &Match) {
   let path = format!("channels/{}/{}/{}", entry.guild, entry.channel, entry.message);
   if let Err(err) = open_url(&format!("discord://-/{path}")) {
      write(Level::Warn, &format!("keyword-notify: a message did not open: {}", err.name()));
      copy(&format!("https://discord.com/{path}"));
      toast("Couldn't open the message. Its link is copied");
   }
}

fn add_server(guild: u64, name: Option<String>) {
   STATE.with_borrow_mut(|state| {
      let known = state.servers.get(&guild);
      if known.is_some() && (name.is_none() || known == name.as_ref()) {
         return;
      }
      state.servers.insert(guild, name.unwrap_or_else(|| unnamed(guild)));
      state.show_settings();
   });
}

async fn replace_servers(ids: Vec<u64>) {
   if ids.is_empty() {
      return;
   }
   let saved = places::saved_servers().await.into_iter().collect::<HashMap<_, _>>();
   STATE.with_borrow_mut(|state| {
      let servers = ids
         .into_iter()
         .map(|id| {
            let name = saved
               .get(&id)
               .or_else(|| state.servers.get(&id))
               .cloned()
               .unwrap_or_else(|| unnamed(id));
            (id, name)
         })
         .collect::<HashMap<_, _>>();
      if servers != state.servers {
         state.servers = servers;
         state.show_settings();
      }
   });
}

async fn update_servers(payload: &Payload) {
   let json = payload.json();
   let event = payload.event();
   if event == Event::ReadySupplemental.name() {
      let guilds = json.get("guilds").map(|guilds| guilds.items()).unwrap_or_default();
      replace_servers(guilds.iter().filter_map(|guild| id_in(guild, "id")).collect()).await;
      return;
   }
   let Some(guild) = id_in(&json, "id") else {
      return;
   };
   if event == Event::GuildCreate.name() {
      add_server(guild, places::name_of_server(&json));
   } else if !is_true(&json, "unavailable") {
      STATE.with_borrow_mut(|state| {
         if state.servers.remove(&guild).is_some() {
            state.show_settings();
         }
      });
   }
}

struct KeywordNotify;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, discord_read],
   description: "Tells you when somebody writes one of your words, or something that fits your regex, on the servers you choose",
   version: "1.0.3",
   author: "Velacord",
   warning: "Saves the last 50 matches on this PC, with the author and the start of the message. If you turn on Catch up, it also searches your servers by itself with your account",
   enabled: false,
)]
impl Plugin for KeywordNotify {
   async fn init() -> Result<(), String> {
      let servers = places::saved_servers().await.into_iter().collect();
      STATE.with_borrow_mut(|state| {
         state.servers = servers;
         state.history = History::load();
         state.show_settings();
      });
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut subscriptions = vec![subscribe(Hook::Message.into(), Event::MessageCreate.name(), everywhere)?];
      for event in [Event::ReadySupplemental, Event::GuildCreate, Event::GuildDelete] {
         match subscribe(Hook::Servers.into(), event.name(), everywhere) {
            Ok(subscription) => subscriptions.push(subscription),
            Err(err) => {
               write(
                  Level::Warn,
                  &format!("keyword-notify: the list of servers may be old, no {}: {}", event.name(), err.name()),
               );
            },
         }
      }
      STATE.with_borrow_mut(|state| {
         state.subscriptions = subscriptions;
         state.restart_catch_up();
      });
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if tag == Hook::Servers {
         update_servers(payload).await;
         return;
      }
      let Some(guild) = payload.guild() else {
         return;
      };
      add_server(guild, None);
      let found = STATE.with_borrow_mut(|state| state.check(&payload.json(), guild));
      if let Some(found) = found {
         announce(&record(found).await);
      }
   }

   async fn deferred(tag: Hook, run: u64) {
      if tag == Hook::CatchUp {
         catch_up::keep_checking(run).await;
      }
   }

   async fn setting_changed(key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| {
         state.show_settings();
         if key == page::CATCH_UP {
            state.restart_catch_up();
         }
      });
   }

   async fn setting_pressed(key: String) {
      if key == page::HISTORY {
         STATE.with_borrow_mut(|state| {
            state.history.clear();
            state.show_settings();
         });
         return;
      }
      let entry = page::match_in(&key)
         .and_then(|index| STATE.with_borrow(|state| state.history.matches().get(index).cloned()));
      if let Some(entry) = entry {
         open(&entry);
      }
   }
}
