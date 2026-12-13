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

const PLUGIN: &str = "edited-time";
const HEADER: u32 = 1;
const UPDATED: u32 = 2;
const KEPT: usize = 8192;
const MUTED: u32 = 0xFF94_9BA4;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "skipMinutes",
      title = "Skip quick fixes",
      description = "Don't mark edits made within this many minutes of sending. 0 marks every edit",
      default = 0.0
   )]
   skip_minutes: f64,
   #[setting(
      key = "showGap",
      title = "Say how much later",
      description = "Adds how long after sending the edit happened, like 2 hours later",
      default = false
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
   decorator: Option<Decorator>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.skip_ms = (options.skip_minutes.clamp(0.0, 1440.0) * 60_000.0) as u64;
      state.show_gap = options.show_gap;
      if let Some(decorator) = &state.decorator {
         decorator.invalidate(None);
      }
   });
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn edited_at(message: &Value) -> Option<u64> {
   let text = message.get("edited_timestamp")?.text()?;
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
         decorator.invalidate(Some(id));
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
   grants: [gateway],
   settings: Options,
   description: "Shows when a message was edited, like edited 14:32, next to the author's name",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for EditedTime {
   async fn init() -> Result<(), String> {
      let decorator = decorate(HEADER, Decoration::MessageHeader.name(), 5).map_err(|err| err.name().to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = match subscribe(UPDATED, Event::MessageUpdate.name(), all) {
         Ok(hook) => vec![hook],
         Err(err) => {
            write(Level::Info, &format!("{PLUGIN}: no message updates: {err:?}"));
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
         match state.edited.get(&id) {
            Some(Some(edited)) => {
               if edited.saturating_sub(clock::snowflake_ms(id)) < state.skip_ms {
                  return None;
               }
               Some(Rendered {
                  pieces: vec![Piece {
                     text:  label(id, *edited, state.show_gap),
                     color: Some(MUTED),
                     icons: Vec::new(),
                  }],
                  tint:   None,
               })
            },
            Some(None) => None,
            None => {
               if state.pending.insert(id) {
                  defer(HEADER, id);
               }
               None
            },
         }
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      let edited = find_message(id).await.and_then(|message| edited_at(&message.json()));
      remember(id, edited);
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      if let Some(id) = id_of(json.get("id"))
         && let Some(edited) = edited_at(&json)
      {
         remember(id, Some(edited));
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
