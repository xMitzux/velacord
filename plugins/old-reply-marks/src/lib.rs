mod clock;

use std::{
   cell::RefCell,
   collections::{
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
      Piece,
      Place,
   },
   past,
};

const PLUGIN: &str = "old-reply-marks";
const HEADER: u32 = 1;
const CREATED: u32 = 2;
const KEPT: usize = 8192;
const REPLY: u64 = 19;
const HOUR_MS: u64 = 3_600_000;
const AMBER: u32 = 0xFFF0_B232;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "hours",
      title = "Mark replies to messages older than",
      about = "In hours. 24 marks replies to anything from before yesterday",
      usual = 24.0
   )]
   hours: f64,
}

#[derive(Default)]
struct State {
   gaps:      HashMap<u64, Option<u64>>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   least_ms:  u64,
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
      state.least_ms = (options.hours.clamp(1.0, 24.0 * 365.0) * HOUR_MS as f64) as u64;
      if let Some(decorator) = &state.decorator {
         decorator.refresh(None);
      }
   });
}

fn gap_of(message: &Tree) -> Option<u64> {
   if message.id("type") != Some(REPLY) {
      return None;
   }
   let id = id_of(message.at("id"))?;
   let target = id_of(
      message
         .at("message_reference")
         .and_then(|reference| reference.at("message_id")),
   )?;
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
         decorator.refresh(Some(id));
      }
   });
}

struct OldReplyMarks;

#[velacord_sdk::plugin(
   options: Options,
   description: "Marks replies to old messages with how much earlier the original was sent, so you know an answer isn't about today",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for OldReplyMarks {
   async fn start() -> Result<(), String> {
      let decorator =
         marks::add(HEADER, Place::MessageHeader, 2).map_err(|err| err.name().to_owned())?;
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
         match state.gaps.get(&id) {
            Some(Some(gap)) if *gap >= state.least_ms => {
               Some(Drawing {
                  pieces: vec![Piece {
                     text:    format!("reply to a message sent {} earlier", clock::span(*gap)),
                     color:   Some(AMBER),
                     symbols: Vec::new(),
                  }],
                  wash:   None,
               })
            },
            Some(_) => None,
            None => {
               if state.pending.insert(id) {
                  app::later(HEADER, id);
               }
               None
            },
         }
      })
   }

   async fn later(_tag: u32, id: u64) {
      let gap = past::message(id).await.and_then(|message| gap_of(&message));
      remember(id, gap);
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      if let Some(id) = id_of(json.at("id")) {
         remember(id, gap_of(&json));
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
