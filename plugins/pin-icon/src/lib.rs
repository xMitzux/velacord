use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Route,
      observe,
   },
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::defer,
   json::Value,
   stores::find_message,
   ui::{
      Decorator,
      Glyph,
      GlyphArt,
      Piece,
      Rendered,
      decorate,
   },
};
use velacord_sdk::{
   Api,
   Decoration,
   Event,
};

const KEPT: usize = 8192;
const PIN_NOTICE: u64 = 6;
const MUTED: u32 = 0xFF94_9BA4;
const PIN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M15.1 2.3a1 1 0 0 1 1.4 0l5.2 5.2a1 1 0 0 1 0 1.4l-1 1a1 1 0 0 1-1.1.2l-3.4 3.4.3 3.6a1 1 0 0 1-.3.8l-1.1 1.1a1 1 0 0 1-1.4 0l-3.3-3.3-5.6 5.6a1 1 0 0 1-1.4-1.4l5.6-5.6-3.3-3.3a1 1 0 0 1 0-1.4l1.1-1.1a1 1 0 0 1 .8-.3l3.6.3 3.4-3.4a1 1 0 0 1 .2-1.1z"/></svg>"#;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "showWord",
      title = "Show the word Pinned",
      description = "Write Pinned next to the pin",
      default = false
   )]
   show_word: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Header,
   Updated,
   Created,
   Pins,
   PinChange,
}

#[derive(Default)]
struct State {
   pinned:    HashMap<u64, bool>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   decorator: Option<Decorator>,
   updates:   Vec<Subscription>,
   observers: Vec<Interceptor>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn remember(id: u64, pinned: bool) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      let before = state.pinned.insert(id, pinned);
      if before.is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.pinned.remove(&old);
         }
      }
      if before != Some(pinned)
         && let Some(decorator) = state.decorator.as_ref()
      {
         decorator.invalidate(Some(id));
      }
   });
}

fn pinned_in(message: &Value) -> Option<(u64, bool)> {
   let id = message.get("id").and_then(|id| id.text()).and_then(|id| id.parse().ok())?;
   let pinned = message.get("pinned").and_then(|pinned| pinned.boolean())?;
   Some((id, pinned))
}

fn pinned_by_notice(message: &Value) -> Option<u64> {
   let kind = message.get("type").and_then(|kind| kind.unsigned())?;
   if kind != PIN_NOTICE {
      return None;
   }
   message
      .get("message_reference")
      .and_then(|reference| reference.get("message_id"))
      .and_then(|id| id.text())
      .and_then(|id| id.parse().ok())
}

fn pin_change(request: &Request) -> Option<(u64, bool)> {
   let (_, after) = request.path.split_once("/pins/")?;
   let id = request
      .message
      .or_else(|| after.split(['/', '?']).next().and_then(|id| id.parse().ok()))?;
   match request.method {
      Method::Put => Some((id, true)),
      Method::Delete => Some((id, false)),
      _ => None,
   }
}

fn every_channel(method: Method) -> Route {
   Route {
      method:   Some(method),
      endpoint: Endpoint::Path(Pattern {
         prefix: "/channels/".to_owned(),
         suffix: None,
      }),
   }
}

struct PinIcon;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   settings: Options,
   tags: Hook,
   description: "Shows a pin next to pinned messages in chat so you can spot them without opening the pins list",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for PinIcon {
   async fn init() -> Result<(), String> {
      let decorator = decorate(Hook::Header.into(), Decoration::MessageHeader.name(), 10)
         .map_err(|err| err.name().to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let updates = vec![
         subscribe(Hook::Updated.into(), Event::MessageUpdate.name(), all)
            .map_err(|err| format!("no message updates: {err:?}"))?,
         subscribe(Hook::Created.into(), Event::MessageCreate.name(), all)
            .map_err(|err| format!("no new messages: {err:?}"))?,
      ];
      let observers = vec![
         observe(Hook::Pins.into(), &Route {
            method:   Some(Method::Get),
            endpoint: Api::Pins.into(),
         }),
         observe(Hook::PinChange.into(), &every_channel(Method::Put)),
         observe(Hook::PinChange.into(), &every_channel(Method::Delete)),
      ];
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.updates = updates;
         state.observers = observers;
      });
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      if tag == Hook::Created {
         if let Some(id) = pinned_by_notice(&json) {
            remember(id, true);
         }
         return;
      }
      if let Some((id, pinned)) = pinned_in(&json) {
         remember(id, pinned);
      }
   }

   async fn discord_response(tag: Hook, request: Request, status: u16, body: &Body) {
      if !(200..300).contains(&status) {
         return;
      }
      if tag == Hook::PinChange {
         if let Some((id, pinned)) = pin_change(&request) {
            remember(id, pinned);
         }
         return;
      }
      for message in body.messages() {
         if let Some(id) = message.id() {
            remember(id, true);
         }
      }
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      let known = STATE.with_borrow(|state| state.pinned.get(&id).copied());
      let Some(pinned) = known else {
         if STATE.with_borrow_mut(|state| state.pending.insert(id)) {
            defer(Hook::Header.into(), id);
         }
         return None;
      };
      if !pinned {
         return None;
      }
      let mut pieces = vec![Piece {
         text:  String::new(),
         color: None,
         icons: vec![Glyph {
            art:   GlyphArt::Svg(PIN.to_owned()),
            color: Some(MUTED),
            uri:   None,
         }],
      }];
      if Options::load().show_word {
         pieces.push(Piece {
            text:  "Pinned".to_owned(),
            color: Some(MUTED),
            icons: Vec::new(),
         });
      }
      Some(Rendered {
         pieces,
         tint: None,
      })
   }

   async fn deferred(_tag: Hook, id: u64) {
      let pinned = find_message(id)
         .await
         .and_then(|message| message.json().get("pinned"))
         .and_then(|pinned| pinned.boolean())
         .unwrap_or(false);
      remember(id, pinned);
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      STATE.with_borrow(|state| {
         if let Some(decorator) = state.decorator.as_ref() {
            decorator.invalidate(None);
         }
      });
   }
}
