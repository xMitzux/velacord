use std::{
   cell::RefCell,
   collections::{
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
      Piece,
      Rendered,
      decorate,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const PLUGIN: &str = "reply-marks";
const HEADER: u32 = 1;
const BODY: u32 = 2;
const CREATED: u32 = 3;
const LOOKUP: u32 = 4;
const KEPT: usize = 8192;
const AUTHORS_KEPT: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Shade {
   #[choice(value = "blue", label = "Blue")]
   Blue,
   #[choice(value = "green", label = "Green")]
   Green,
   #[choice(value = "pink", label = "Pink")]
   Pink,
   #[choice(value = "gold", label = "Gold")]
   Gold,
   #[choice(value = "purple", label = "Purple")]
   Purple,
}

impl Shade {
   const fn rgb(self) -> u32 {
      match self {
         Self::Blue => 0x5DADEC,
         Self::Green => 0x57F287,
         Self::Pink => 0xEB459E,
         Self::Gold => 0xF0B232,
         Self::Purple => 0xB18CFF,
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "shade",
      title = "Color",
      description = "The color of the mark",
      default = Shade::Blue
   )]
   shade:   Shade,
   #[setting(
      key = "tint",
      title = "Color the message text too",
      description = "Gives the text of replies to you a light shade of the same color",
      default = false
   )]
   tint:    bool,
   #[setting(
      key = "pinged",
      title = "Also mark replies that pinged you",
      description = "Discord already highlights those, so they are left alone unless you turn this on",
      default = false
   )]
   pinged:  bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
   Plain,
   ToMe { pinged: bool },
}

#[derive(Default)]
struct State {
   verdicts:  HashMap<u64, Verdict>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   authors:   HashMap<u64, u64>,
   color:     u32,
   tint:      bool,
   pinged:    bool,
   header:    Option<Decorator>,
   body:      Option<Decorator>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn invalidate(state: &State, id: Option<u64>) {
   for decorator in [&state.header, &state.body].into_iter().flatten() {
      decorator.invalidate(id);
   }
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.color = options.shade.rgb();
      state.tint = options.tint;
      state.pinged = options.pinged;
      invalidate(state, None);
   });
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn learn_author(id: u64, author: u64) {
   STATE.with_borrow_mut(|state| {
      if state.authors.len() >= AUTHORS_KEPT {
         state.authors.clear();
      }
      state.authors.insert(id, author);
   });
}

fn remember(id: u64, verdict: Verdict) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      let before = state.verdicts.insert(id, verdict);
      if before.is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.verdicts.remove(&old);
         }
      }
      if before != Some(verdict) {
         invalidate(state, Some(id));
      }
   });
}

fn pinged(message: &Value, me: u64) -> bool {
   message
      .get("mentions")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .any(|user| id_of(user.get("id")) == Some(me))
}

async fn judge(message: &Value) -> Verdict {
   let Some(me) = current_user() else {
      return Verdict::Plain;
   };
   let author = message.get("author").and_then(|author| id_of(author.get("id")));
   if author == Some(me) {
      return Verdict::Plain;
   }
   let Some(target) = id_of(message.get("message_reference").and_then(|reference| reference.get("message_id"))) else {
      return Verdict::Plain;
   };
   let kind = message.get("type").and_then(|kind| kind.unsigned()).unwrap_or(0);
   if kind != 19 {
      return Verdict::Plain;
   }
   let mut replied_to = message
      .get("referenced_message")
      .and_then(|reference| reference.get("author"))
      .and_then(|author| id_of(author.get("id")));
   if replied_to.is_none() {
      replied_to = STATE.with_borrow(|state| state.authors.get(&target).copied());
   }
   if replied_to.is_none() {
      replied_to = find_message(target)
         .await
         .and_then(|original| original.json().get("author"))
         .and_then(|author| id_of(author.get("id")));
   }
   if replied_to == Some(me) {
      Verdict::ToMe {
         pinged: pinged(message, me),
      }
   } else {
      Verdict::Plain
   }
}

struct ReplyMarks;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   description: "Marks replies to your messages in a color of your choice, also the ones that didn't ping you",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReplyMarks {
   async fn init() -> Result<(), String> {
      let header = decorate(HEADER, Decoration::MessageHeader.name(), 4).map_err(|err| err.name().to_owned())?;
      let body = decorate(BODY, Decoration::MessageText.name(), 0)
         .inspect_err(|err| write(Level::Info, &format!("{PLUGIN}: no text color: {}", err.name())))
         .ok();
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
         state.header = Some(header);
         state.body = body;
         state.hooks = hooks;
      });
      apply(&Options::load());
      Ok(())
   }

   fn render(tag: u32, id: u64) -> Option<Rendered> {
      STATE.with_borrow_mut(|state| {
         let Some(verdict) = state.verdicts.get(&id).copied() else {
            if state.pending.insert(id) {
               defer(LOOKUP, id);
            }
            return None;
         };
         let Verdict::ToMe { pinged } = verdict else {
            return None;
         };
         if pinged && !state.pinged {
            return None;
         }
         if tag == BODY {
            return state.tint.then(|| Rendered {
               pieces: Vec::new(),
               tint:   Some(0x6600_0000 | state.color),
            });
         }
         Some(Rendered {
            pieces: vec![Piece {
               text:  "replied to you".to_owned(),
               color: Some(0xFF00_0000 | state.color),
               icons: Vec::new(),
            }],
            tint:   None,
         })
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      let Some(message) = find_message(id).await else {
         remember(id, Verdict::Plain);
         return;
      };
      let json = message.json();
      let verdict = judge(&json).await;
      remember(id, verdict);
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      let Some(id) = id_of(json.get("id")) else {
         return;
      };
      if let Some(author) = json.get("author").and_then(|author| id_of(author.get("id"))) {
         learn_author(id, author);
      }
      let verdict = judge(&json).await;
      remember(id, verdict);
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
