use std::cell::RefCell;

use velacord::plugin::{
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   ui::toast,
};
use velacord_sdk::Event;

const SESSIONS_REPLACE: &str = "SESSIONS_REPLACE";
const SETTINGS_PATH: &str = "/users/@me/settings-proto/1";
const STATUS_FIELD: u64 = 11;
const PLAYING: u64 = 0;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Target {
   #[choice(value = "dnd", label = "Do Not Disturb")]
   Dnd,
   #[choice(value = "idle", label = "Idle")]
   Idle,
   #[choice(value = "online", label = "Online")]
   Online,
   #[choice(value = "invisible", label = "Invisible")]
   Invisible,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "statusToSet",
      title = "Status while playing",
      description = "The status you get while Discord shows you playing a game",
      default = Target::Dnd
   )]
   status_to_set: Target,
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Sessions,
   Settings,
}

#[derive(Default)]
struct State {
   hooks:    Vec<Subscription>,
   status:   Option<String>,
   playing:  bool,
   saved:    Option<String>,
   expected: Option<String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn decode_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() * 3 / 4);
   let mut buffer = 0u32;
   let mut bits = 0;
   for byte in text.bytes() {
      if byte == b'=' {
         break;
      }
      let value = match byte {
         b'A'..=b'Z' => byte - b'A',
         b'a'..=b'z' => byte - b'a' + 26,
         b'0'..=b'9' => byte - b'0' + 52,
         b'+' | b'-' => 62,
         b'/' | b'_' => 63,
         b'\n' | b'\r' | b' ' => continue,
         _ => return None,
      };
      buffer = (buffer << 6) | u32::from(value);
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(u8::try_from((buffer >> bits) & 0xFF).ok()?);
      }
   }
   Some(out)
}

fn encode_base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let joined = chunk
         .iter()
         .enumerate()
         .fold(0u32, |acc, (at, byte)| acc | (u32::from(*byte) << (16 - 8 * at)));
      for at in 0..4 {
         if at <= chunk.len() {
            let index = (joined >> (18 - 6 * at)) & 0x3F;
            out.push(char::from(ALPHABET[index as usize]));
         } else {
            out.push('=');
         }
      }
   }
   out
}

fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
   let mut value = 0u64;
   for shift in (0..64).step_by(7) {
      let byte = *bytes.get(*at)?;
      *at += 1;
      value |= u64::from(byte & 0x7F) << shift;
      if byte & 0x80 == 0 {
         return Some(value);
      }
   }
   None
}

fn field(bytes: &[u8], wanted: u64) -> Option<Option<&[u8]>> {
   let mut at = 0;
   let mut found = None;
   while at < bytes.len() {
      let key = varint(bytes, &mut at)?;
      let (number, wire) = (key >> 3, key & 7);
      match wire {
         0 => {
            varint(bytes, &mut at)?;
         },
         1 => at += 8,
         2 => {
            let length = usize::try_from(varint(bytes, &mut at)?).ok()?;
            let end = at.checked_add(length)?;
            let body = bytes.get(at..end)?;
            if number == wanted {
               found = Some(body);
            }
            at = end;
         },
         5 => at += 4,
         _ => return None,
      }
   }
   Some(found)
}

fn status_in(proto: &str) -> Option<Option<String>> {
   let bytes = decode_base64(proto)?;
   let Some(settings) = field(&bytes, STATUS_FIELD)? else {
      return Some(None);
   };
   let Some(wrapper) = field(settings, 1)? else {
      return Some(None);
   };
   let Some(text) = field(wrapper, 1)? else {
      return Some(None);
   };
   Some(Some(String::from_utf8_lossy(text).into_owned()))
}

fn length_delimited(number: u64, body: &[u8]) -> Vec<u8> {
   let mut out = Vec::with_capacity(body.len() + 3);
   let mut key = (number << 3) | 2;
   let mut length = body.len() as u64;
   loop {
      let byte = u8::try_from(key & 0x7F).unwrap_or(0);
      key >>= 7;
      if key == 0 {
         out.push(byte);
         break;
      }
      out.push(byte | 0x80);
   }
   loop {
      let byte = u8::try_from(length & 0x7F).unwrap_or(0);
      length >>= 7;
      if length == 0 {
         out.push(byte);
         break;
      }
      out.push(byte | 0x80);
   }
   out.extend_from_slice(body);
   out
}

fn status_proto(status: &str) -> String {
   let wrapper = length_delimited(1, status.as_bytes());
   let settings = length_delimited(1, &wrapper);
   encode_base64(&length_delimited(STATUS_FIELD, &settings))
}

fn label(status: &str) -> &str {
   match status {
      "dnd" => "Do Not Disturb",
      "idle" => "Idle",
      "invisible" => "Invisible",
      "online" => "Online",
      other => other,
   }
}

async fn set_status(status: &str) -> bool {
   STATE.with_borrow_mut(|state| state.expected = Some(status.to_owned()));
   let body = format!("{{\"settings\":\"{}\"}}", status_proto(status));
   let result = send(Write {
      method: WriteMethod::Patch,
      path:   SETTINGS_PATH.to_owned(),
      body:   Some(body),
   })
   .await;
   match result {
      Ok(response) if (200..300).contains(&response.status) => {
         STATE.with_borrow_mut(|state| state.status = Some(status.to_owned()));
         true
      },
      Ok(response) => {
         write(Level::Warn, &format!("auto-dnd-while-playing: HTTP {}", response.status));
         false
      },
      Err(err) => {
         write(Level::Warn, &format!("auto-dnd-while-playing: {err:?}"));
         false
      },
   }
}

fn heard_status(status: String) {
   STATE.with_borrow_mut(|state| {
      if state.expected.as_deref() == Some(status.as_str()) {
         state.expected = None;
      } else if state.status.as_deref() != Some(status.as_str()) {
         state.saved = None;
         state.expected = None;
      }
      state.status = Some(status);
   });
}

fn playing_in(sessions: &Value) -> bool {
   sessions.items().iter().any(|session| {
      session
         .get("activities")
         .is_some_and(|activities| {
            activities
               .items()
               .iter()
               .any(|activity| activity.get("type").and_then(|kind| kind.unsigned()) == Some(PLAYING))
         })
   })
}

async fn real_status() -> Option<String> {
   let response = match get(SETTINGS_PATH.to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => response,
      Ok(response) => {
         write(Level::Warn, &format!("auto-dnd-while-playing: reading the status returned {}", response.status));
         return None;
      },
      Err(err) => {
         write(Level::Warn, &format!("auto-dnd-while-playing: reading the status failed: {err:?}"));
         return None;
      },
   };
   let proto = Value::parse(&response.body)?.get("settings")?.text()?;
   Some(status_in(&proto)?.unwrap_or_else(|| "online".to_owned()))
}

async fn follow_games(playing: bool) {
   let changed = STATE.with_borrow_mut(|state| {
      let changed = state.playing != playing;
      state.playing = playing;
      changed
   });
   if !changed {
      return;
   }
   let target = Options::load().status_to_set.as_str();
   if playing {
      let Some(current) = real_status().await else {
         return;
      };
      if current == target || current == "invisible" {
         return;
      }
      STATE.with_borrow_mut(|state| state.saved = Some(current));
      if set_status(target).await {
         toast(&format!("Playing a game: status set to {}", label(target)));
      } else {
         STATE.with_borrow_mut(|state| state.saved = None);
         toast("Could not change your status for the game");
      }
      return;
   }
   let Some(saved) = STATE.with_borrow_mut(|state| state.saved.take()) else {
      return;
   };
   if real_status().await.is_none_or(|current| current == saved || current != target) {
      return;
   }
   if set_status(&saved).await {
      toast(&format!("Game closed: status set back to {}", label(&saved)));
   } else {
      toast("Could not set your status back after the game");
   }
}

struct AutoDndWhilePlaying;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [gateway, discord_write],
   description: "Switches your status to Do Not Disturb (or another status you pick) while you play a game and switches it back afterwards",
   warning: "Changes the status of your account by itself when a game starts and ends. If Discord closes during a game, the status stays changed",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AutoDndWhilePlaying {
   async fn init() -> Result<(), String> {
      let all = || {
         Filter {
            channel: None,
            guild:   None,
            author:  None,
         }
      };
      let hooks = vec![
         subscribe(Hook::Ready.into(), Event::Ready.name(), all()).map_err(|err| err.name().to_owned())?,
         subscribe(Hook::Sessions.into(), SESSIONS_REPLACE, all())
            .map_err(|_| "This Discord version does not report the games you play".to_owned())?,
         subscribe(Hook::Settings.into(), Event::UserSettingsProtoUpdate.name(), all())
            .map_err(|err| err.name().to_owned())?,
      ];
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Ready => {
            let account = json.get("user").and_then(|user| user.get("id")).and_then(|id| id.unsigned());
            if account != current_user() {
               return;
            }
            let status = json
               .get("user_settings_proto")
               .and_then(|proto| proto.text())
               .and_then(|proto| status_in(&proto))
               .map(|found| found.unwrap_or_else(|| "online".to_owned()));
            STATE.with_borrow_mut(|state| {
               state.status = status;
               state.saved = None;
               state.expected = None;
            });
            if let Some(sessions) = json.get("sessions") {
               follow_games(playing_in(&sessions)).await;
            }
         },
         Hook::Sessions => follow_games(playing_in(&json)).await,
         Hook::Settings => {
            let Some(settings) = json.get("settings") else {
               return;
            };
            if settings.get("type").and_then(|kind| kind.unsigned()) != Some(1) {
               return;
            }
            let partial = json.get("partial").and_then(|flag| flag.boolean()).unwrap_or(false);
            let Some(found) = settings
               .get("proto")
               .and_then(|proto| proto.text())
               .and_then(|proto| status_in(&proto))
            else {
               return;
            };
            match found {
               Some(status) => heard_status(status),
               None if !partial => heard_status("online".to_owned()),
               None => {},
            }
         },
      }
   }
}
