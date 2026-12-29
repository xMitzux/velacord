use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Note,
      PictureShape,
   },
};

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "camera",
      title = "Also for cameras",
      about = "Alert when someone in your call turns on their camera",
      usual = true
   )]
   camera: bool,
   #[option(
      key = "stops",
      title = "Also when they stop",
      about = "Alert when a stream or camera in your call ends",
      usual = false
   )]
   stops:  bool,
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
   hooks:  Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value
      .as_text()
      .and_then(|id| id.parse().ok())
      .or_else(|| value.as_id())
}

fn voice_of(state: &Tree) -> Option<(u64, Voice)> {
   let user = id_of(state.at("user_id"))?;
   let flag = |key: &str| {
      state
         .field(key)
         .and_then(|flag| flag.as_truth())
         .unwrap_or(false)
   };
   Some((user, Voice {
      channel: id_of(state.at("channel_id")),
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
         if let Some(user) = id_of(Some(user)) {
            state.voices.remove(&user);
         }
      }
   });
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()).filter(|text| !text.is_empty()),
      Cell::Bytes(bytes) => {
         String::from_utf8(bytes.clone())
            .ok()
            .filter(|text| !text.is_empty())
      },
      _ => None,
   }
}

fn text_in(value: Option<&Tree>, key: &str) -> Option<String> {
   value?.field(key)?.as_text().filter(|text| !text.is_empty())
}

async fn who(user: u64, state: &Tree) -> (String, Option<String>) {
   let member = state.at("member");
   let profile = member.as_ref().and_then(|member| member.at("user"));
   let mut name = text_in(member.as_ref(), "nick")
      .or_else(|| text_in(profile.as_ref(), "global_name"))
      .or_else(|| text_in(profile.as_ref(), "username"));
   let mut avatar = text_in(profile.as_ref(), "avatar");
   if name.is_none() || avatar.is_none() {
      let rows = past::ask(
         "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), \
          '$.username'), json_extract(CAST(v AS TEXT), '$.avatar') FROM users WHERE k = ? LIMIT 1"
            .to_owned(),
         vec![format!("{user:020}")],
      )
      .await
      .ok();
      if let Some(row) = rows.as_ref().and_then(|rows| rows.rows.first()) {
         name = name
            .or_else(|| cell_text(row.first()))
            .or_else(|| cell_text(row.get(1)));
         avatar = avatar.or_else(|| cell_text(row.get(2)));
      }
   }
   (
      name.unwrap_or_else(|| "Someone".to_owned()),
      avatar.map(|hash| format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size=128")),
   )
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
      let all = Only::ALL;
      let hooks = [
         Event::VoiceStateUpdate,
         Event::ReadySupplemental,
         Event::GuildCreate,
         Event::CallCreate,
         Event::PassiveUpdateV2,
      ]
      .into_iter()
      .map(|event| event.name())
      .filter_map(|event| {
         events::listen(0u32, event, all)
            .inspect_err(|err| app::note(&format!("screenshare-alert: no {event}: {err:?}")))
            .ok()
      })
      .collect::<Vec<_>>();
      if hooks.is_empty() {
         return Err("no voice events in this build".to_owned());
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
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
