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
      Place,
   },
   past,
};

const PLUGIN: &str = "dim-messages";
const BODY: u32 = 1;
const CREATED: u32 = 2;
const KEPT: usize = 8192;
const GREY: u32 = 0x0080_848E;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Strength {
   #[offer(value = "light", label = "A little")]
   Light,
   #[offer(value = "medium", label = "Clearly")]
   Medium,
   #[offer(value = "strong", label = "A lot")]
   Strong,
}

impl Strength {
   const fn alpha(self) -> u32 {
      match self {
         Self::Light => 0x70,
         Self::Medium => 0xA8,
         Self::Strong => 0xD8,
      }
   }
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "bots",
      title = "Fade bots and webhooks",
      about = "Messages from bots, apps and webhooks show faded",
      usual = true
   )]
   bots:     bool,
   #[option(
      key = "people",
      title = "Fade these people",
      about = "Their messages show faded, without hiding or blocking them",
      usual = "",
      ids = "people"
   )]
   people:   String,
   #[option(
      key = "words",
      title = "Fade messages with these words",
      about = "One per line. Upper and lower case don't matter",
      usual = "",
      lines
   )]
   words:    String,
   #[option(
      key = "strength",
      title = "How faded",
      about = "How far the text fades toward grey",
      usual = Strength::Medium
   )]
   strength: Strength,
}

#[derive(Default)]
struct State {
   bots:      bool,
   people:    BTreeSet<u64>,
   words:     Vec<String>,
   tint:      u32,
   faded:     HashMap<u64, bool>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   decorator: Option<Marker>,
   hooks:     Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value.as_id().or_else(|| value.as_text()?.parse().ok())
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.bots = options.bots;
      state.people = options
         .people
         .split(|letter: char| letter == ',' || letter.is_whitespace())
         .filter_map(|part| part.trim().parse().ok())
         .collect();
      state.words = options
         .words
         .lines()
         .map(|word| word.trim().to_lowercase())
         .filter(|word| !word.is_empty())
         .collect();
      state.tint = (options.strength.alpha() << 24) | GREY;
      state.faded.clear();
      state.order.clear();
      state.pending.clear();
      if let Some(decorator) = &state.decorator {
         decorator.refresh(None);
      }
   });
}

fn active(state: &State) -> bool {
   state.bots || !state.people.is_empty() || !state.words.is_empty()
}

fn should_fade(message: &Tree) -> bool {
   let author = message.at("author");
   let author_id = author.as_ref().and_then(|author| id_of(author.at("id")));
   if author_id.is_some() && author_id == app::me() {
      return false;
   }
   let bot = author
      .as_ref()
      .and_then(|author| author.at("bot"))
      .and_then(|bot| bot.as_truth())
      .unwrap_or(false)
      || message.at("webhook_id").is_some_and(|hook| {
         hook.as_text().is_some_and(|text| !text.is_empty()) || hook.as_id().is_some()
      });
   STATE.with_borrow(|state| {
      if state.bots && bot {
         return true;
      }
      if author_id.is_some_and(|author| state.people.contains(&author)) {
         return true;
      }
      if state.words.is_empty() {
         return false;
      }
      let content = message.text("content").unwrap_or_default().to_lowercase();
      state
         .words
         .iter()
         .any(|word| content.contains(word.as_str()))
   })
}

fn remember(id: u64, faded: bool) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      let before = state.faded.insert(id, faded);
      if before.is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.faded.remove(&old);
         }
      }
      if before != Some(faded)
         && let Some(decorator) = &state.decorator
      {
         decorator.refresh(Some(id));
      }
   });
}

struct DimMessages;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows messages from bots, people you pick or with words you pick in a faded color, so the chat you care about stands out",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DimMessages {
   async fn start() -> Result<(), String> {
      let decorator =
         marks::add(BODY, Place::MessageText, -5).map_err(|err| err.name().to_owned())?;
      let all = Only::ALL;
      let hooks = match events::listen(CREATED, Event::MessageCreate, all) {
         Ok(hook) => vec![hook],
         Err(err) => {
            app::note(&format!("{PLUGIN}: no new messages: {err:?}"));
            Vec::new()
         },
      };
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.hooks = hooks;
      });
      apply(&Options::load());
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         if !active(state) {
            return None;
         }
         match state.faded.get(&id) {
            Some(true) => {
               Some(Drawing {
                  pieces: Vec::new(),
                  wash:   Some(state.tint),
               })
            },
            Some(false) => None,
            None => {
               if state.pending.insert(id) {
                  app::later(BODY, id);
               }
               None
            },
         }
      })
   }

   async fn later(_tag: u32, id: u64) {
      let faded = past::message(id)
         .await
         .is_some_and(|message| should_fade(&message));
      remember(id, faded);
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      if let Some(id) = id_of(json.at("id")) {
         remember(id, should_fade(&json));
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
