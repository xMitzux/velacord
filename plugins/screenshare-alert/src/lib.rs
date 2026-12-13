use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   ui::{
      PictureShape,
      notify,
      notify_picture,
   },
};
use velacord_sdk::Event;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "camera",
      title = "Also for cameras",
      description = "Alert when someone in your call turns on their camera",
      default = true
   )]
   camera: bool,
   #[setting(
      key = "stops",
      title = "Also when they stop",
      description = "Alert when a stream or camera in your call ends",
      default = false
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
   hooks:  Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.text().and_then(|id| id.parse().ok()).or_else(|| value.unsigned())
}

fn voice_of(state: &Value) -> Option<(u64, Voice)> {
   let user = id_of(state.get("user_id"))?;
   let flag = |key: &str| state.get(key).and_then(|flag| flag.boolean()).unwrap_or(false);
   Some((user, Voice {
      channel: id_of(state.get("channel_id")),
      stream:  flag("self_stream"),
      video:   flag("self_video"),
   }))
}

fn seed_list(list: Option<Value>) {
   let Some(list) = list.filter(|list| list.kind() == Kind::Array) else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      for item in list.items() {
         if let Some((user, voice)) = voice_of(&item) {
            state.voices.insert(user, voice);
         }
      }
   });
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()).filter(|text| !text.is_empty()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok().filter(|text| !text.is_empty()),
      _ => None,
   }
}

fn text_in(value: Option<&Value>, key: &str) -> Option<String> {
   value?.get(key)?.text().filter(|text| !text.is_empty())
}

async fn who(user: u64, state: &Value) -> (String, Option<String>) {
   let member = state.get("member");
   let profile = member.as_ref().and_then(|member| member.get("user"));
   let mut name = text_in(member.as_ref(), "nick")
      .or_else(|| text_in(profile.as_ref(), "global_name"))
      .or_else(|| text_in(profile.as_ref(), "username"));
   let mut avatar = text_in(profile.as_ref(), "avatar");
   if name.is_none() || avatar.is_none() {
      let rows = sql(
         "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), \
          '$.username'), json_extract(CAST(v AS TEXT), '$.avatar') FROM users WHERE k = ? LIMIT 1"
            .to_owned(),
         vec![format!("{user:020}")],
      )
      .await
      .ok();
      if let Some(row) = rows.as_ref().and_then(|rows| rows.rows.first()) {
         name = name.or_else(|| cell_text(row.first())).or_else(|| cell_text(row.get(1)));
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

async fn handle_update(state: &Value) {
   let Some((user, voice)) = voice_of(state) else {
      return;
   };
   let me = current_user();
   let before = STATE.with_borrow_mut(|stored| {
      if Some(user) == me {
         stored.mine = voice.channel;
      }
      stored.voices.insert(user, voice)
   });
   if Some(user) == me {
      return;
   }
   let mine = STATE.with_borrow(|stored| stored.mine);
   let Some(before) = before else {
      return;
   };
   if mine.is_none() || voice.channel != mine || before.channel != voice.channel {
      return;
   }
   let found = changes(before, voice, &Options::load());
   if found.is_empty() {
      return;
   }
   let (name, avatar) = who(user, state).await;
   let title = format!("{name} {}", found.join(" and "));
   let body = "In your voice call";
   match avatar {
      Some(url) => notify_picture(&title, Some(body), false, &url, PictureShape::Circle),
      None => notify(&title, Some(body), false),
   }
}

struct ScreenshareAlert;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   description: "Alerts you when someone in your voice call starts streaming or turns on their camera",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for ScreenshareAlert {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = [Event::VoiceStateUpdate.name(), Event::GuildCreate.name(), Event::Ready.name()]
         .into_iter()
         .filter_map(|event| {
            subscribe(0, event, all)
               .inspect_err(|err| write(Level::Info, &format!("screenshare-alert: no {event}: {err:?}")))
               .ok()
         })
         .collect::<Vec<_>>();
      if hooks.is_empty() {
         return Err("no voice events in this build".to_owned());
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      match payload.event().as_str() {
         "VOICE_STATE_UPDATE" => handle_update(&json).await,
         "GUILD_CREATE" => seed_list(json.get("voice_states")),
         "READY" => {
            if let Some(guilds) = json.get("guilds") {
               for guild in guilds.items() {
                  seed_list(guild.get("voice_states"));
               }
            }
         },
         _ => {},
      }
   }
}
