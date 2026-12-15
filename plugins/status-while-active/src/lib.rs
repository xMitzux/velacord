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
   storage,
   ui::toast,
};
use velacord_sdk::Event;

const SETTINGS_PATH: &str = "/users/@me/settings-proto/1";
const STATUS_FIELD: u64 = 11;
const SAVED_KEY: &str = "statusBeforeVoice";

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
      key = "statusInVoice",
      title = "Status while in voice",
      description = "The status you get while you are in a voice channel or call",
      default = Target::Dnd
   )]
   status_in_voice: Target,
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Voice,
   Settings,
}

#[derive(Default)]
struct State {
   hooks:    Vec<Subscription>,
   status:   Option<String>,
   voice:    Option<Option<u64>>,
   expected: Option<String>,
   target:   Option<Target>,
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

fn push_varint(out: &mut Vec<u8>, mut value: u64) {
   loop {
      let byte = u8::try_from(value & 0x7F).unwrap_or(0);
      value >>= 7;
      if value == 0 {
         out.push(byte);
         return;
      }
      out.push(byte | 0x80);
   }
}

fn length_delimited(number: u64, body: &[u8]) -> Vec<u8> {
   let mut out = Vec::with_capacity(body.len() + 4);
   push_varint(&mut out, (number << 3) | 2);
   push_varint(&mut out, body.len() as u64);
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

fn target() -> Target {
   STATE.with_borrow_mut(|state| *state.target.get_or_insert_with(|| Options::load().status_in_voice))
}

fn saved_status() -> Option<String> {
   storage::get(SAVED_KEY)
      .and_then(|text| Value::parse(&text))
      .and_then(|value| value.text())
      .filter(|status| !status.is_empty())
}

fn remember_saved(status: Option<&str>) {
   match status {
      Some(status) => {
         if let Err(err) = storage::set(SAVED_KEY, &format!("\"{status}\"")) {
            write(Level::Warn, &format!("status-while-active: could not keep the old status: {err:?}"));
         }
      },
      None => storage::delete(SAVED_KEY),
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
         write(Level::Warn, &format!("status-while-active: HTTP {}", response.status));
         false
      },
      Err(err) => {
         write(Level::Warn, &format!("status-while-active: {err:?}"));
         false
      },
   }
}

fn heard_status(status: String) {
   STATE.with_borrow_mut(|state| {
      if state.expected.as_deref() == Some(status.as_str()) {
         state.expected = None;
      } else if state.status.as_deref() != Some(status.as_str()) {
         if state.status.is_some() {
            remember_saved(None);
         }
         state.expected = None;
      }
      state.status = Some(status);
   });
}

async fn current_status() -> Option<String> {
   let fetched = match get(SETTINGS_PATH.to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => {
         Value::parse(&response.body)
            .and_then(|body| body.get("settings"))
            .and_then(|proto| proto.text())
            .and_then(|proto| status_in(&proto))
      },
      _ => None,
   };
   let status = fetched?.unwrap_or_else(|| "online".to_owned());
   STATE.with_borrow_mut(|state| state.status = Some(status.clone()));
   Some(status)
}

async fn joined() {
   let wanted = target().as_str();
   let Some(current) = current_status().await else {
      return;
   };
   if current == wanted || current == "invisible" {
      return;
   }
   remember_saved(Some(&current));
   if set_status(wanted).await {
      toast(&format!("In voice: status set to {}", label(wanted)));
   } else {
      remember_saved(None);
      toast("Couldn't change your status for voice");
   }
}

async fn left() {
   let Some(saved) = saved_status() else {
      return;
   };
   remember_saved(None);
   let Some(current) = current_status().await else {
      return;
   };
   if current == saved || current != target().as_str() {
      return;
   }
   if set_status(&saved).await {
      toast(&format!("Left voice: status set back to {}", label(&saved)));
   } else {
      toast("Couldn't set your status back after voice");
   }
}

fn own_voice_in_ready(json: &Value, me: u64) -> Option<u64> {
   json
      .get("guilds")
      .map(|guilds| guilds.items())
      .unwrap_or_default()
      .iter()
      .flat_map(|guild| guild.get("voice_states").map(|states| states.items()).unwrap_or_default())
      .find(|state| state.get("user_id").and_then(|id| id.unsigned()) == Some(me))
      .and_then(|state| state.get("channel_id").and_then(|id| id.unsigned()))
}

async fn follow_voice(channel: Option<u64>) {
   let before = STATE.with_borrow_mut(|state| state.voice.replace(channel));
   let Some(before) = before else {
      return;
   };
   match (before, channel) {
      (None, Some(_)) => joined().await,
      (Some(_), None) => left().await,
      _ => {},
   }
}

struct StatusWhileActive;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [gateway, discord_write],
   description: "Switches your status to Do Not Disturb (or another status you pick) while you are in voice and switches it back when you leave",
   warning: "Changes your Discord status by itself when you join or leave voice",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StatusWhileActive {
   async fn init() -> Result<(), String> {
      let all = || {
         Filter {
            channel: None,
            guild:   None,
            author:  None,
         }
      };
      let voice = subscribe(Hook::Voice.into(), Event::VoiceStateUpdate.name(), all())
         .map_err(|_| "This Discord version doesn't tell plugins when you join voice".to_owned())?;
      let mut hooks = vec![voice];
      for (hook, event) in [(Hook::Ready, Event::Ready), (Hook::Settings, Event::UserSettingsProtoUpdate)] {
         match subscribe(hook.into(), event.name(), all()) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{} is not followed: {err:?}", event.name())),
         }
      }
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
            let voice = current_user().and_then(|me| own_voice_in_ready(&json, me));
            STATE.with_borrow_mut(|state| {
               state.status = status;
               state.expected = None;
               state.voice = Some(voice);
            });
         },
         Hook::Voice => {
            let Some(me) = current_user() else {
               return;
            };
            if json.get("user_id").and_then(|id| id.unsigned()) != Some(me) {
               return;
            }
            let channel = json.get("channel_id").and_then(|id| id.unsigned());
            follow_voice(channel).await;
         },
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

   async fn setting_changed(_key: OptionsKey, options: Options) {
      let picked = options.status_in_voice;
      STATE.with_borrow_mut(|state| state.target = Some(picked));
      toast(&format!("Saved. In voice you will show as {}", label(picked.as_str())));
   }
}
