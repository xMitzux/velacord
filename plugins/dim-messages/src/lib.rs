use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
      VecDeque,
   },
};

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
   stores::find_message,
   ui::{
      Decorator,
      Rendered,
      decorate,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const PLUGIN: &str = "dim-messages";
const BODY: u32 = 1;
const CREATED: u32 = 2;
const KEPT: usize = 8192;
const GREY: u32 = 0x0080_848E;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Strength {
   #[choice(value = "light", label = "A little")]
   Light,
   #[choice(value = "medium", label = "Clearly")]
   Medium,
   #[choice(value = "strong", label = "A lot")]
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "bots",
      title = "Fade bots and webhooks",
      description = "Messages from bots, apps and webhooks show faded",
      default = true
   )]
   bots:     bool,
   #[setting(
      key = "people",
      title = "Fade these people",
      description = "Their messages show faded, without hiding or blocking them",
      default = "",
      ids = "users"
   )]
   people:   String,
   #[setting(
      key = "words",
      title = "Fade messages with these words",
      description = "One per line. Upper and lower case don't matter",
      default = "",
      multiline
   )]
   words:    String,
   #[setting(
      key = "strength",
      title = "How faded",
      description = "How far the text fades toward grey",
      default = Strength::Medium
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
   decorator: Option<Decorator>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.unsigned().or_else(|| value.text()?.parse().ok())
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
         decorator.invalidate(None);
      }
   });
}

fn active(state: &State) -> bool {
   state.bots || !state.people.is_empty() || !state.words.is_empty()
}

fn should_fade(message: &Value) -> bool {
   let author = message.get("author");
   let author_id = author.as_ref().and_then(|author| id_of(author.get("id")));
   if author_id.is_some() && author_id == current_user() {
      return false;
   }
   let bot = author
      .as_ref()
      .and_then(|author| author.get("bot"))
      .and_then(|bot| bot.boolean())
      .unwrap_or(false)
      || message.get("webhook_id").is_some_and(|hook| hook.text().is_some_and(|text| !text.is_empty()) || hook.unsigned().is_some());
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
      let content = message.get("content").and_then(|content| content.text()).unwrap_or_default().to_lowercase();
      state.words.iter().any(|word| content.contains(word.as_str()))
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
         decorator.invalidate(Some(id));
      }
   });
}

struct DimMessages;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   description: "Shows messages from bots, people you pick or with words you pick in a faded color, so the chat you care about stands out",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DimMessages {
   async fn init() -> Result<(), String> {
      let decorator = decorate(BODY, Decoration::MessageText.name(), -5).map_err(|err| err.name().to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = match subscribe(CREATED, Event::MessageCreate.name(), all) {
         Ok(hook) => vec![hook],
         Err(err) => {
            write(Level::Info, &format!("{PLUGIN}: no new messages: {err:?}"));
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

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      STATE.with_borrow_mut(|state| {
         if !active(state) {
            return None;
         }
         match state.faded.get(&id) {
            Some(true) => Some(Rendered {
               pieces: Vec::new(),
               tint:   Some(state.tint),
            }),
            Some(false) => None,
            None => {
               if state.pending.insert(id) {
                  defer(BODY, id);
               }
               None
            },
         }
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      let faded = find_message(id).await.is_some_and(|message| should_fade(&message.json()));
      remember(id, faded);
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      if let Some(id) = id_of(json.get("id")) {
         remember(id, should_fade(&json));
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
