mod clock;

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
   host::defer,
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

const PLUGIN: &str = "old-reply-marks";
const HEADER: u32 = 1;
const CREATED: u32 = 2;
const KEPT: usize = 8192;
const REPLY: u64 = 19;
const HOUR_MS: u64 = 3_600_000;
const AMBER: u32 = 0xFFF0_B232;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "hours",
      title = "Mark replies to messages older than",
      description = "In hours. 24 marks replies to anything from before yesterday",
      default = 24.0
   )]
   hours: f64,
}

#[derive(Default)]
struct State {
   gaps:      HashMap<u64, Option<u64>>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   least_ms:  u64,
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
      state.least_ms = (options.hours.clamp(1.0, 24.0 * 365.0) * HOUR_MS as f64) as u64;
      if let Some(decorator) = &state.decorator {
         decorator.invalidate(None);
      }
   });
}

fn gap_of(message: &Value) -> Option<u64> {
   if message.get("type").and_then(|kind| kind.unsigned()) != Some(REPLY) {
      return None;
   }
   let id = id_of(message.get("id"))?;
   let target = id_of(message.get("message_reference").and_then(|reference| reference.get("message_id")))?;
   let sent = clock::snowflake_ms(id);
   let original = clock::snowflake_ms(target);
   sent.checked_sub(original)
}

fn remember(id: u64, gap: Option<u64>) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      let before = state.gaps.insert(id, gap);
      if before.is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.gaps.remove(&old);
         }
      }
      if before != Some(gap)
         && let Some(decorator) = &state.decorator
      {
         decorator.invalidate(Some(id));
      }
   });
}

struct OldReplyMarks;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   description: "Marks replies to old messages with how much earlier the original was sent, so you know an answer isn't about today",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for OldReplyMarks {
   async fn init() -> Result<(), String> {
      let decorator = decorate(HEADER, Decoration::MessageHeader.name(), 2).map_err(|err| err.name().to_owned())?;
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
      STATE.with_borrow_mut(|state| match state.gaps.get(&id) {
         Some(Some(gap)) if *gap >= state.least_ms => Some(Rendered {
            pieces: vec![Piece {
               text:  format!("reply to a message sent {} earlier", clock::span(*gap)),
               color: Some(AMBER),
               icons: Vec::new(),
            }],
            tint:   None,
         }),
         Some(_) => None,
         None => {
            if state.pending.insert(id) {
               defer(HEADER, id);
            }
            None
         },
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      let gap = find_message(id).await.and_then(|message| gap_of(&message.json()));
      remember(id, gap);
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      if let Some(id) = id_of(json.get("id")) {
         remember(id, gap_of(&json));
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
