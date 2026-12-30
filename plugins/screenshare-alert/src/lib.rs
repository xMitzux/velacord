use std::collections::HashMap;

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   events,
   events::{
      Event,
      Heard,
   },
   names,
   screen,
   screen::{
      Note,
      PictureShape,
   },
};

velacord_sdk::options! {
   camera = switch(on),
      "Also for cameras",
      "Alert when someone in your call turns on their camera";

   stops = switch(off),
      "Also when they stop",
      "Alert when a stream or camera in your call ends";
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Voice {
   channel: Option<u64>,
   stream:  bool,
   video:   bool,
}

#[derive(Default)]
struct State {
   voices: HashMap<u64, Voice>,
   mine:   Option<u64>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn voice_of(state: &Tree) -> Option<(u64, Voice)> {
   let user = state.id("user_id")?;
   let flag = |key: &str| {
      state
         .field(key)
         .and_then(|flag| flag.as_truth())
         .unwrap_or(false)
   };
   Some((user, Voice {
      channel: state.channel(),
      stream:  flag("self_stream"),
      video:   flag("self_video"),
   }))
}

const LISTS: [&str; 3] = ["voice_states", "updated_voice_states", "guilds"];

fn voices_in(json: &Tree) -> Vec<(u64, Voice)> {
   match json.sort() {
      Kind::List => json.items().iter().flat_map(voices_in).collect(),
      Kind::Object if json.at("user_id").is_some() => voice_of(json).into_iter().collect(),
      Kind::Object => {
         LISTS
            .into_iter()
            .filter_map(|key| json.field(key))
            .flat_map(|list| voices_in(&list))
            .collect()
      },
      _ => Vec::new(),
   }
}

impl State {
   fn learn(&mut self, me: Option<u64>, user: u64, voice: Voice) -> Option<Voice> {
      if Some(user) == me {
         self.mine = voice.channel;
      }
      self.voices.insert(user, voice)
   }

   fn beside_me(&self, before: Option<Voice>, after: Voice) -> Option<Voice> {
      before.filter(|before| {
         self.mine.is_some() && after.channel == self.mine && before.channel == after.channel
      })
   }
}

fn seed(json: &Tree, fresh: bool) {
   let me = app::me();
   let found = voices_in(json);
   STATE.with_borrow_mut(|state| {
      if fresh {
         state.voices.clear();
         state.mine = None;
      }
      for (user, voice) in found {
         state.learn(me, user, voice);
      }
   });
}

fn forget(users: Option<Tree>) {
   let Some(users) = users else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      for user in users.items() {
         if let Some(user) = Some(user).and_then(|value| value.id("")) {
            state.voices.remove(&user);
         }
      }
   });
}

async fn who(user: u64, state: &Tree) -> (String, Option<String>) {
   let seen = state.at("member/user").and_then(|person| person.read());
   let mut person: names::Person = seen.unwrap_or_default();
   if person.name().is_none() || person.avatar.is_none() {
      let kept = names::profile(user).await.unwrap_or_default();
      person = names::Person {
         id:          Some(user),
         global_name: person.name().or_else(|| kept.name()),
         username:    None,
         avatar:      person.avatar.or(kept.avatar),
      };
   }
   let name = state.word("member/nick").or_else(|| person.name());
   let name = name.unwrap_or_else(|| "Someone".to_owned());
   (name, person.picture())
}

fn changes(before: Voice, after: Voice, options: &Options) -> Vec<&'static str> {
   let mut found = Vec::new();
   if !before.stream && after.stream {
      found.push("started streaming");
   }
   if options.camera && !before.video && after.video {
      found.push("turned on their camera");
   }
   if options.stops && before.stream && !after.stream {
      found.push("stopped streaming");
   }
   if options.stops && options.camera && before.video && !after.video {
      found.push("turned off their camera");
   }
   found
}

async fn handle_update(state: &Tree) {
   let Some((user, voice)) = voice_of(state) else {
      return;
   };
   let me = app::me();
   let before = STATE.with_borrow_mut(|stored| {
      let before = stored.learn(me, user, voice);
      stored.beside_me(before, voice)
   });
   let Some(before) = before.filter(|_| Some(user) != me) else {
      return;
   };
   let found = changes(before, voice, &Options::load());
   if found.is_empty() {
      return;
   }
   let (name, avatar) = who(user, state).await;
   let title = format!("{name} {}", found.join(" and "));
   let body = "In your voice call";
   match avatar {
      Some(url) => screen::notify(&Note::new(&title, body).with(&url, PictureShape::Circle)),
      None => screen::notify(&Note::new(&title, body)),
   }
}

struct ScreenshareAlert;

#[velacord_sdk::plugin(
   options: Options,
   description: "Alerts you when someone in your voice call starts streaming or turns on their camera",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for ScreenshareAlert {
   async fn start() -> Result<(), String> {
      if !events::watch(
         [
            Event::VoiceStateUpdate,
            Event::ReadySupplemental,
            Event::GuildCreate,
            Event::CallCreate,
            Event::PassiveUpdateV2,
         ]
         .map(|event| (0u32, event)),
      ) {
         return Err("who is in a call can't be followed here".to_owned());
      }
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      match payload.name.clone().as_str() {
         "VOICE_STATE_UPDATE" => handle_update(&json).await,
         "READY_SUPPLEMENTAL" => seed(&json, true),
         "GUILD_CREATE" | "CALL_CREATE" => seed(&json, false),
         "PASSIVE_UPDATE_V2" => {
            seed(&json, false);
            forget(json.at("removed_voice_states"));
         },
         _ => {},
      }
   }
}

#[cfg(test)]
mod tests {
   use super::{
      State,
      Voice,
   };

   const ME: Option<u64> = Some(1);

   fn voice(channel: u64, stream: bool) -> Voice {
      Voice {
         channel: Some(channel),
         stream,
         video: false,
      }
   }

   #[test]
   fn someone_who_was_there_before_counts() {
      let mut state = State::default();
      state.learn(ME, 2, voice(10, false));
      state.learn(ME, 1, voice(10, false));
      let before = state.learn(ME, 2, voice(10, true));
      assert!(
         state
            .beside_me(before, voice(10, true))
            .is_some_and(|before| !before.stream)
      );
   }

   #[test]
   fn other_channels_and_newcomers_stay_quiet() {
      let mut state = State::default();
      state.learn(ME, 2, voice(10, false));
      assert!(
         state
            .beside_me(Some(voice(10, false)), voice(10, true))
            .is_none()
      );
      state.learn(ME, 1, voice(20, false));
      assert!(
         state
            .beside_me(Some(voice(10, false)), voice(10, true))
            .is_none()
      );
      assert!(
         state
            .beside_me(Some(voice(10, false)), voice(20, false))
            .is_none()
      );
      assert!(state.beside_me(None, voice(20, false)).is_none());
   }
}
