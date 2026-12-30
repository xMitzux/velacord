mod icons;
mod voices;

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
};

use crate::{
   icons::Drawings,
   voices::Voices,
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

velacord_sdk::options! {
   member_list = switch(on),
      "Tags in the member list",
      "The icon after a name in the member list and in your list of direct messages";

   message_headers = switch(on),
      "Next to names in the chat",
      "The icon after the name above a message";
}

struct State {
   options:  Options,
   voices:   Voices,
   drawings: Drawings,
   members:  Option<Marker>,
   headers:  Option<Marker>,
   hooks:    Vec<Listener>,
}

impl State {
   fn redraw(&self, user: Option<u64>) {
      for decorator in [&self.members, &self.headers].into_iter().flatten() {
         decorator.refresh(user);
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

velacord_sdk::memory! {
   STATE: Option<State>;
}

fn beside_names(spot: Hook, decoration: Place) -> Option<Marker> {
   match marks::add(spot, decoration, 0) {
      Ok(decorator) => Some(decorator),
      Err(err) => {
         app::note(&format!(
            "no icons at {} here: {}",
            decoration.name(),
            err.name()
         ));
         None
      },
   }
}

fn still_there(event: &Tree) -> bool {
   event.truth("unavailable").unwrap_or(false)
}

fn follow(voices: &mut Voices, tag: Hook, event: &Tree) {
   match tag {
      Hook::One => voices.read(event, None),
      Hook::Several => {
         let server = event.guild();
         for key in ["voice_states", "updated_voice_states"] {
            for voice in event.list(key) {
               voices.read(&voice, server);
            }
         }
         for user in event
            .list("removed_voice_states")
            .iter()
            .filter_map(Tree::as_id)
         {
            voices.stand_up(user, server);
         }
      },
      Hook::SignIn => {
         voices.forget_servers();
         for guild in event.list("guilds") {
            voices.read_server(&guild);
         }
      },
      Hook::Server => voices.read_server(event),
      Hook::Call => {
         for voice in event.list("voice_states") {
            voices.read(&voice, None);
         }
      },
      Hook::ServerGone if !still_there(event) => {
         if let Some(server) = event.id("id") {
            voices.forget_server(server);
         }
      },
      Hook::CallGone if !still_there(event) => {
         if let Some(channel) = event.channel() {
            voices.forget_call(channel);
         }
      },
      Hook::ServerGone | Hook::CallGone | Hook::Members | Hook::Headers => {},
   }
}

struct VoiceIndicator;

#[velacord_sdk::plugin(
   description: "Puts a small icon next to people who are in voice right now, also when they are muted or deafened",
   version: "0.1.2",
   author: "Velacord",
   enabled: false,
   tags: Hook,
   options: Options,
)]
impl Plugin for VoiceIndicator {
   async fn start() -> Result<(), String> {
      let state = State {
         options:  Options::load(),
         voices:   Voices::default(),
         drawings: Drawings::new(),
         members:  beside_names(Hook::Members, Place::MemberName),
         headers:  beside_names(Hook::Headers, Place::AuthorName),
         hooks:    Vec::new(),
      };
      if state.members.is_none() && state.headers.is_none() {
         return Err("Icons next to names don't work in this Discord version".to_owned());
      }
      STATE.set(Some(state));
      for (tag, event) in EVENTS {
         let everywhere = Only::ALL;
         match events::listen(tag, event, everywhere) {
            Ok(hook) => {
               STATE.with_borrow_mut(|state| {
                  if let Some(state) = state {
                     state.hooks.push(hook);
                  }
               })
            },
            Err(err) => {
               app::warn(&format!(
                  "{} can't be read, some icons may be missing: {}",
                  event.name(),
                  err.name()
               ));
            },
         }
      }
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let event = payload;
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

   fn draw(tag: Hook, user: u64) -> Option<Drawing> {
      STATE.with_borrow(|state| {
         let state = state.as_ref().filter(|state| state.wanted(tag))?;
         let sound = state.voices.sound(user)?;
         Some(Drawing::row([state.drawings.piece(sound)]))
      })
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         if let Some(state) = state {
            state.options = options;
            state.redraw(None);
         }
      });
   }
}
