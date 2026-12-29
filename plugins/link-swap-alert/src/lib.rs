mod links;

use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Tree,
   app,
   data,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   screen::{
      self,
      Note,
   },
};

const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const GRACE_MS: u64 = 120_000;
const MOST_KEPT: usize = 20_000;
const MOST_MARKED: usize = 1_000;
const AMBER: u32 = 0xFFF0_A020;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   Header,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "notify_dms",
      title = "Notify me in DMs",
      about = "Send a notification when a link is swapped in a direct message or group chat",
      usual = true
   )]
   notify_dms: bool,
   #[option(
      key = "bots",
      title = "Also bots",
      about = "Watch messages from bots too. They change their messages often, so this is off by default",
      usual = false
   )]
   bots:       bool,
}

#[derive(Default)]
struct State {
   seen:      HashMap<u64, BTreeSet<String>>,
   order:     VecDeque<u64>,
   marked:    HashSet<u64>,
   marks:     VecDeque<u64>,
   decorator: Option<Marker>,
   hooks:     Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn urls(content: &str) -> BTreeSet<String> {
   links::links_in(content)
      .into_iter()
      .map(|link| link.url.to_lowercase())
      .collect()
}

fn remember(id: u64, found: BTreeSet<String>) {
   STATE.with_borrow_mut(|state| {
      if state.seen.insert(id, found).is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > MOST_KEPT {
         if let Some(old) = state.order.pop_front() {
            state.seen.remove(&old);
         }
      }
   });
}

fn mark(id: u64) {
   STATE.with_borrow_mut(|state| {
      if state.marked.insert(id) {
         state.marks.push_back(id);
      }
      while state.marks.len() > MOST_MARKED {
         if let Some(old) = state.marks.pop_front() {
            state.marked.remove(&old);
         }
      }
      if let Some(decorator) = &state.decorator {
         decorator.refresh(Some(id));
      }
   });
}

fn watched(json: &Tree, bots: bool) -> Option<u64> {
   let author = json.at("author")?;
   let id = author.id("id")?;
   if Some(id) == app::me() {
      return None;
   }
   if !bots
      && (author.truth("bot") == Some(true)
         || json
            .at("webhook_id")
            .is_some_and(|hook| hook.sort() != data::Kind::Nothing))
   {
      return None;
   }
   json.id("id")
}

async fn updated(json: &Tree) {
   let options = Options::load();
   let Some(content) = json.text("content") else {
      return;
   };
   let Some(id) = json.id("id") else {
      return;
   };
   let fresh = urls(&content);
   let before = STATE.with_borrow(|state| state.seen.get(&id).cloned());
   remember(id, fresh.clone());
   let Some(before) = before else {
      return;
   };
   if watched(json, options.bots).is_none() {
      return;
   }
   let added = fresh.difference(&before).cloned().collect::<Vec<_>>();
   if added.is_empty() {
      return;
   }
   let posted = (id >> 22) + DISCORD_EPOCH;
   if app::clock().saturating_sub(posted) < GRACE_MS {
      return;
   }
   mark(id);
   let private = json
      .at("guild_id")
      .is_none_or(|guild| guild.sort() == data::Kind::Nothing);
   if private && options.notify_dms {
      let name = json
         .at("author")
         .and_then(|author| {
            ["global_name", "username"]
               .into_iter()
               .find_map(|key| author.field(key)?.as_text())
         })
         .unwrap_or_else(|| "Someone".to_owned());
      let host = links::host_of(&added[0]);
      let minutes = app::clock().saturating_sub(posted) / 60_000;
      screen::notify(&Note::new(
         "A link was swapped",
         &format!(
            "{name} changed a message from {minutes} minutes ago to link to {host}. Look closely before you click"
         ),
      ));
   }
}

struct LinkSwapAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Marks messages whose link was added or changed by an edit after they were posted, a trick to slip a scam link into a message people already trust",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for LinkSwapAlert {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hooks = vec![
         events::listen(Hook::Created, Event::MessageCreate, all)?,
         events::listen(Hook::Updated, Event::MessageUpdate, all)?,
      ];
      let decorator = match marks::add(Hook::Header, Place::MessageHeader, 0) {
         Ok(decorator) => Some(decorator),
         Err(err) => {
            app::note(&format!(
               "link-swap-alert: no header decoration: {}",
               err.name()
            ));
            None
         },
      };
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.decorator = decorator;
      });
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      STATE
         .with_borrow(|state| state.marked.contains(&id))
         .then(|| {
            Drawing {
               pieces: vec![Piece {
                  text:    "link changed after posting".to_owned(),
                  color:   Some(AMBER),
                  symbols: Vec::new(),
               }],
               wash:   None,
            }
         })
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Created => {
            if let (Some(id), Some(content)) = (json.id("id"), json.text("content")) {
               remember(id, urls(&content));
            }
         },
         Hook::Updated => updated(&json).await,
         Hook::Header => {},
      }
   }
}
