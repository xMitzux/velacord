mod icons;
mod voices;

use std::cell::RefCell;

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   json::Value,
   log::{
      Level,
      write,
   },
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

use crate::{
   icons::Drawings,
   voices::{
      Voices,
      list,
      number,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Members,
   Headers,
   One,
   Several,
   SignIn,
   Server,
   ServerGone,
   Call,
   CallGone,
}

const EVENTS: [(Hook, Event); 8] = [
   (Hook::SignIn, Event::ReadySupplemental),
   (Hook::One, Event::VoiceStateUpdate),
   (Hook::Several, Event::VoiceStateUpdateBatch),
   (Hook::Several, Event::PassiveUpdateV2),
   (Hook::Server, Event::GuildCreate),
   (Hook::ServerGone, Event::GuildDelete),
   (Hook::Call, Event::CallCreate),
   (Hook::CallGone, Event::CallDelete),
];

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "memberList",
      title = "Show in the member list",
      description = "The icon after a name in the member list and in your list of direct messages",
      default = true
   )]
   member_list:     bool,
   #[setting(
      key = "messageHeaders",
      title = "Show in message headers",
      description = "The icon after the name above a message",
      default = true
   )]
   message_headers: bool,
}

struct State {
   options:  Options,
   voices:   Voices,
   drawings: Drawings,
   members:  Option<Decorator>,
   headers:  Option<Decorator>,
   hooks:    Vec<Subscription>,
}

impl State {
   fn redraw(&self, user: Option<u64>) {
      for decorator in [&self.members, &self.headers].into_iter().flatten() {
         decorator.invalidate(user);
      }
   }

   fn wanted(&self, spot: Hook) -> bool {
      match spot {
         Hook::Members => self.options.member_list,
         Hook::Headers => self.options.message_headers,
         _ => false,
      }
   }
}

thread_local! {
   static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn beside_names(spot: Hook, decoration: Decoration) -> Option<Decorator> {
   match decorate(spot.into(), decoration.name(), 0) {
      Ok(decorator) => Some(decorator),
      Err(err) => {
         write(
            Level::Info,
            &format!("no icons at {} here: {}", decoration.name(), err.name()),
         );
         None
      },
   }
}

fn still_there(event: &Value) -> bool {
   event
      .get("unavailable")
      .and_then(|unavailable| unavailable.boolean())
      .unwrap_or(false)
}

fn follow(voices: &mut Voices, tag: Hook, event: &Value) {
   match tag {
      Hook::One => voices.read(event, None),
      Hook::Several => {
         let server = number(event, "guild_id");
         for key in ["voice_states", "updated_voice_states"] {
            for voice in list(event, key) {
               voices.read(&voice, server);
            }
         }
         for user in list(event, "removed_voice_states").iter().filter_map(Value::unsigned) {
            voices.stand_up(user, server);
         }
      },
      Hook::SignIn => {
         voices.forget_servers();
         for guild in list(event, "guilds") {
            voices.read_server(&guild);
         }
      },
      Hook::Server => voices.read_server(event),
      Hook::Call => {
         for voice in list(event, "voice_states") {
            voices.read(&voice, None);
         }
      },
      Hook::ServerGone if !still_there(event) => {
         if let Some(server) = number(event, "id") {
            voices.forget_server(server);
         }
      },
      Hook::CallGone if !still_there(event) => {
         if let Some(channel) = number(event, "channel_id") {
            voices.forget_call(channel);
         }
      },
      Hook::ServerGone | Hook::CallGone | Hook::Members | Hook::Headers => {},
   }
}

struct VoiceIndicator;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Puts a small icon next to people who are in voice right now, also when they are muted or deafened",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
   tags: Hook,
   settings: Options,
)]
impl Plugin for VoiceIndicator {
   async fn init() -> Result<(), String> {
      let state = State {
         options:  Options::load(),
         voices:   Voices::default(),
         drawings: Drawings::new(),
         members:  beside_names(Hook::Members, Decoration::MemberName),
         headers:  beside_names(Hook::Headers, Decoration::AuthorName),
         hooks:    Vec::new(),
      };
      if state.members.is_none() && state.headers.is_none() {
         return Err("Icons next to names don't work in this Discord version".to_owned());
      }
      STATE.set(Some(state));
      for (tag, event) in EVENTS {
         let everywhere = Filter {
            channel: None,
            guild:   None,
            author:  None,
         };
         match subscribe(tag.into(), event.name(), everywhere) {
            Ok(hook) => STATE.with_borrow_mut(|state| {
               if let Some(state) = state {
                  state.hooks.push(hook);
               }
            }),
            Err(err) => {
               write(
                  Level::Warn,
                  &format!("{} can't be read, some icons may be missing: {}", event.name(), err.name()),
               );
            },
         }
      }
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let event = payload.json();
      STATE.with_borrow_mut(|state| {
         let Some(state) = state else {
            return;
         };
         follow(&mut state.voices, tag, &event);
         for user in state.voices.changed() {
            state.redraw(Some(user));
         }
      });
   }

   fn render(tag: Hook, user: u64) -> Option<Rendered> {
      STATE.with_borrow(|state| {
         let state = state.as_ref().filter(|state| state.wanted(tag))?;
         let sound = state.voices.sound(user)?;
         Some(Rendered {
            pieces: vec![state.drawings.piece(sound)],
            tint:   None,
         })
      })
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         if let Some(state) = state {
            state.options = options;
            state.redraw(None);
         }
      });
   }
}
