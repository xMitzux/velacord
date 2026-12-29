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

const PLUGIN: &str = "edited-time";
const HEADER: u32 = 1;
const UPDATED: u32 = 2;
const KEPT: usize = 8192;
const MUTED: u32 = 0xFF94_9BA4;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "skipMinutes",
      title = "Skip quick fixes",
      about = "Don't mark edits made within this many minutes of sending. 0 marks every edit",
      usual = 0.0
   )]
   skip_minutes: f64,
   #[option(
      key = "showGap",
      title = "Say how much later",
      about = "Adds how long after sending the edit happened, like 2 hours later",
      usual = false
   )]
   show_gap:     bool,
}

#[derive(Default)]
struct State {
   edited:    HashMap<u64, Option<u64>>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   skip_ms:   u64,
   show_gap:  bool,
   decorator: Option<Marker>,
   hooks:     Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.skip_ms = (options.skip_minutes.clamp(0.0, 1440.0) * 60_000.0) as u64;
      state.show_gap = options.show_gap;
      if let Some(decorator) = &state.decorator {
         decorator.refresh(None);
      }
   });
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value.as_id().or_else(|| value.as_text()?.parse().ok())
}

fn edited_at(message: &Tree) -> Option<u64> {
   let text = message.text("edited_timestamp")?;
   clock::iso_ms(&text)
}

fn remember(id: u64, edited: Option<u64>) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      let before = state.edited.insert(id, edited);
      if before.is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.edited.remove(&old);
         }
      }
      if before != Some(edited)
         && let Some(decorator) = &state.decorator
      {
         decorator.refresh(Some(id));
      }
   });
}

fn label(id: u64, edited: u64, show_gap: bool) -> String {
   let sent = clock::snowflake_ms(id);
   let when = if clock::day_key(sent) == clock::day_key(edited) {
      clock::time(edited)
   } else {
      clock::full(edited)
   };
   if show_gap && edited > sent {
      format!("edited {when}, {} later", clock::span(edited - sent))
   } else {
      format!("edited {when}")
   }
}

struct EditedTime;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows when a message was edited, like edited 14:32, next to the author's name",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for EditedTime {
   async fn start() -> Result<(), String> {
      let decorator =
         marks::add(HEADER, Place::MessageHeader, 5).map_err(|err| err.name().to_owned())?;
      let all = Only::ALL;
      let hooks = match events::listen(UPDATED, Event::MessageUpdate, all) {
         Ok(hook) => vec![hook],
         Err(err) => {
            app::note(&format!("{PLUGIN}: no message updates: {err:?}"));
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
         match state.edited.get(&id) {
            Some(Some(edited)) => {
               if edited.saturating_sub(clock::snowflake_ms(id)) < state.skip_ms {
                  return None;
               }
               Some(Drawing {
                  pieces: vec![Piece {
                     text:    label(id, *edited, state.show_gap),
                     color:   Some(MUTED),
                     symbols: Vec::new(),
                  }],
                  wash:   None,
               })
            },
            Some(None) => None,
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
      let edited = past::message(id)
         .await
         .and_then(|message| edited_at(&message));
      remember(id, edited);
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      if let Some(id) = id_of(json.at("id"))
         && let Some(edited) = edited_at(&json)
      {
         remember(id, Some(edited));
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
