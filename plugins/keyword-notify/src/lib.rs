mod catch_up;
mod history;
mod keywords;
mod page;
mod places;

use std::collections::HashMap;

use history::{
   History,
   Match,
};
use page::Choices;
use velacord_sdk::{
   Hold,
   Tree,
   app,
   clock,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   options,
   screen,
   screen::Note,
};

const LONGEST_SNIPPET: usize = 140;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
   Servers,
   CatchUp,
}

#[derive(Default)]
struct State {
   servers: HashMap<u64, String>,
   choices: Option<Choices>,
   history: History,
   run:     u64,
}

velacord_sdk::memory! {
   STATE: State;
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
   fn bring_settings(&mut self) {
      page::show(&self.servers, self.history.matches());
      self.choices = Some(Choices::read(&self.servers));
   }

   fn watched(&self) -> Vec<u64> {
      let Some(choices) = self
         .choices
         .as_ref()
         .filter(|choices| !choices.keywords.list.is_empty())
      else {
         return Vec::new();
      };
      self
         .servers
         .keys()
         .copied()
         .filter(|server| choices.watches(*server))
         .collect()
   }

   fn check(&mut self, message: &Tree, guild: u64) -> Option<Found> {
      let choices = self.choices.as_ref()?;
      if choices.keywords.list.is_empty() || !choices.watches(guild) {
         return None;
      }
      let content = message.word("content")?;
      let author = message.at("author")?;
      let is_mine = author.id("id") == app::me();
      let is_automatic = author.yes("bot") || message.id("webhook_id").is_some();
      let id = message.id("id")?;
      if is_mine || is_automatic || self.history.has_seen(id) {
         return None;
      }
      let (keyword, text) = choices.keywords.list.iter().find_map(|keyword| {
         let text = keyword.find(&content, choices.whole_words)?;
         Some((keyword.line.clone(), text))
      })?;
      let channel = message.channel()?;
      self.history.mark_seen(id);
      Some(Found {
         keyword,
         text,
         guild,
         channel,
         message: id,
         author: author
            .word("global_name")
            .or_else(|| author.word("username"))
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
         app::later(Hook::CatchUp, self.run);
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
   places::name_of_channel(channel).await.map_or_else(
      || format!("{server} \u{b7} a channel whose name is missing"),
      |channel| format!("{server} \u{b7} #{channel}"),
   )
}

async fn record(found: Found) -> Match {
   let entry = Match {
      at:      clock::made(found.message),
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
      state.bring_settings();
   });
   entry
}

fn announce(entry: &Match) {
   screen::notify(&Note::new(
      &format!("\u{201c}{}\u{201d} in {}", entry.text, entry.place),
      &format!("{}: {}", entry.author, entry.snippet),
   ));
}

fn open(entry: &Match) {
   let path = format!(
      "channels/{}/{}/{}",
      entry.guild, entry.channel, entry.message
   );
   if let Err(err) = screen::open_link(&format!("discord://-/{path}")) {
      app::warn(&format!(
         "keyword-notify: a message did not open: {}",
         err.name()
      ));
      screen::copy(&format!("https://discord.com/{path}"));
      screen::toast("Couldn't open the message. Its link is copied");
   }
}

fn note_server(guild: u64, name: Option<String>) {
   STATE.with_borrow_mut(|state| {
      let known = state.servers.get(&guild);
      if known.is_some() && (name.is_none() || known == name.as_ref()) {
         return;
      }
      state
         .servers
         .insert(guild, name.unwrap_or_else(|| unnamed(guild)));
      state.bring_settings();
   });
}

async fn replace_servers(ids: Vec<u64>) {
   if ids.is_empty() {
      return;
   }
   let saved = places::saved_servers()
      .await
      .into_iter()
      .collect::<HashMap<_, _>>();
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
         state.bring_settings();
      }
   });
}

async fn update_servers(payload: &Heard) {
   let json = payload;
   let event = payload.name.clone();
   if event == Event::ReadySupplemental.name() {
      let guilds = json.list("guilds");
      replace_servers(guilds.iter().filter_map(|guild| guild.id("id")).collect()).await;
      return;
   }
   let Some(guild) = json.id("id") else {
      return;
   };
   if event == Event::GuildCreate.name() {
      note_server(guild, places::name_of_server(&json));
   } else if !json.yes("unavailable") {
      STATE.with_borrow_mut(|state| {
         if state.servers.remove(&guild).is_some() {
            state.bring_settings();
         }
      });
   }
}

struct KeywordNotify;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Tells you when somebody writes one of your words, or something that fits your regex, on the servers you choose",
   version: "1.0.3",
   author: "Velacord",
   warning: "Saves the last 50 matches on this PC, with the author and the start of the message. If you turn on Catch up, it also searches your servers by itself with your account",
   enabled: false,
)]
impl Plugin for KeywordNotify {
   async fn start() -> Result<(), String> {
      let servers = places::saved_servers().await.into_iter().collect();
      STATE.with_borrow_mut(|state| {
         state.servers = servers;
         state.history = History::load();
         state.bring_settings();
      });
      let everywhere = Only::ALL;
      events::listen(Hook::Message, Event::MessageCreate, everywhere).hold()?;
      events::watch([
         (Hook::Servers, Event::ReadySupplemental),
         (Hook::Servers, Event::GuildCreate),
         (Hook::Servers, Event::GuildDelete),
      ]);
      STATE.with_borrow_mut(|state| {
         state.restart_catch_up();
      });
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Servers {
         update_servers(payload).await;
         return;
      }
      let Some(guild) = payload.guild() else {
         return;
      };
      note_server(guild, None);
      let found = STATE.with_borrow_mut(|state| state.check(payload, guild));
      if let Some(found) = found {
         announce(&record(found).await);
      }
   }

   async fn later(tag: Hook, run: u64) {
      if tag == Hook::CatchUp {
         catch_up::keep_checking(run).await;
      }
   }

   async fn changed(key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| {
         state.bring_settings();
         if key == page::CATCH_UP {
            state.restart_catch_up();
         }
      });
   }

   async fn pressed(key: String) {
      if key == page::HISTORY {
         STATE.with_borrow_mut(|state| {
            state.history.clear();
            state.bring_settings();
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
