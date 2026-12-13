use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::{
   discord_write_handler::RequestVerdict,
   messages_handler::Verdict,
};
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
      get,
   },
   discord_write::intercept_requests,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      now,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
   },
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      insert_composer,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Event,
};

const SETTINGS_PATH: &str = "/users/@me/settings-proto/1";
const STATUS_FIELD: u64 = 11;
const CONFIRM_MS: u64 = 60_000;
const RESTORE_DELAY_MS: u32 = 250;
const ZERO_GUILD: &str = "00000000000000000000";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Scope {
   #[choice(value = "servers", label = "Only in server channels")]
   Servers,
   #[choice(value = "everywhere", label = "In servers and DMs")]
   Everywhere,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "hideTyping",
      title = "Hide typing while invisible",
      description = "Others don't see that you are typing while your status is invisible",
      default = true
   )]
   hide_typing: bool,
   #[setting(
      key = "warnFirst",
      title = "Warn before my first message while invisible",
      description = "Holds the first message you send while invisible, because sending shows that you are active. Press Enter again to send it",
      default = true
   )]
   warn_first:  bool,
   #[setting(
      key = "warnWhere",
      title = "Warn where",
      description = "Where the warning before your first message applies",
      default = Scope::Servers
   )]
   scope:       Scope,
}

#[derive(Clone, Copy)]
struct Settings {
   hide_typing: bool,
   warn_first:  bool,
   scope:       Scope,
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Proto,
   Sessions,
   ChannelCreate,
   Typing,
   Send,
   Restore,
   Channels,
}

struct Held {
   text:    String,
   channel: u64,
   at:      u64,
}

#[derive(Default)]
struct State {
   hooks:          Vec<Subscription>,
   typing:         Option<Interceptor>,
   send:           Option<SendHook>,
   proto_status:   Option<String>,
   session_status: Option<String>,
   dms:            HashSet<u64>,
   held:           Option<Held>,
   restore:        Option<String>,
   confirmed:      bool,
   settings:       Option<Settings>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn settings_from(options: &Options) -> Settings {
   Settings {
      hide_typing: options.hide_typing,
      warn_first:  options.warn_first,
      scope:       options.scope,
   }
}

fn settings() -> Settings {
   if let Some(known) = STATE.with_borrow(|state| state.settings) {
      return known;
   }
   let fresh = settings_from(&Options::load());
   STATE.with_borrow_mut(|state| state.settings = Some(fresh));
   fresh
}

fn invisible() -> bool {
   STATE.with_borrow(|state| {
      state
         .proto_status
         .as_deref()
         .or(state.session_status.as_deref())
         == Some("invisible")
   })
}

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

fn set_proto_status(status: String) {
   STATE.with_borrow_mut(|state| {
      if status != "invisible" {
         state.confirmed = false;
         state.held = None;
      }
      state.proto_status = Some(status);
   });
}

fn learn_proto(json: &Value) {
   let Some(settings) = json.get("settings") else {
      return;
   };
   if settings.get("type").and_then(|kind| kind.unsigned()) != Some(1) {
      return;
   }
   let partial = json
      .get("partial")
      .and_then(|flag| flag.boolean())
      .unwrap_or(false);
   let Some(found) = settings
      .get("proto")
      .and_then(|proto| proto.text())
      .and_then(|proto| status_in(&proto))
   else {
      return;
   };
   match found {
      Some(status) => set_proto_status(status),
      None if !partial => set_proto_status("online".to_owned()),
      None => {},
   }
}

fn learn_ready(json: &Value) {
   if let Some(found) = json
      .get("user_settings_proto")
      .and_then(|proto| proto.text())
      .and_then(|proto| status_in(&proto))
   {
      set_proto_status(found.unwrap_or_else(|| "online".to_owned()));
   }
   if let Some(channels) = json.get("private_channels") {
      let found = channels
         .items()
         .iter()
         .filter_map(|channel| channel.get("id")?.unsigned())
         .collect::<Vec<_>>();
      STATE.with_borrow_mut(|state| state.dms.extend(found));
   }
}

fn learn_sessions(json: &Value) {
   if json.kind() != JsonKind::Array {
      return;
   }
   let status = json
      .items()
      .iter()
      .find(|session| session.get("session_id").and_then(|id| id.text()).as_deref() == Some("all"))
      .and_then(|session| session.get("status")?.text())
      .filter(|status| !status.is_empty());
   if let Some(status) = status {
      STATE.with_borrow_mut(|state| {
         if state.proto_status.is_none() && status != "invisible" {
            state.confirmed = false;
         }
         state.session_status = Some(status);
      });
   }
}

async fn fetch_status() {
   if STATE.with_borrow(|state| state.proto_status.is_some()) {
      return;
   }
   match get(SETTINGS_PATH.to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => {
         let found = Value::parse(&response.body)
            .and_then(|body| body.get("settings"))
            .and_then(|proto| proto.text())
            .and_then(|proto| status_in(&proto));
         if let Some(found) = found
            && STATE.with_borrow(|state| state.proto_status.is_none())
         {
            set_proto_status(found.unwrap_or_else(|| "online".to_owned()));
         }
      },
      Ok(response) => write(Level::Info, &format!("invisible-guard: status HTTP {}", response.status)),
      Err(err) => write(Level::Info, &format!("invisible-guard: status {err:?}")),
   }
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn load_dms() {
   let rows = match sql(
      "SELECT k FROM channels WHERE k LIKE ?".to_owned(),
      vec![format!("{ZERO_GUILD}:%")],
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Info, &format!("invisible-guard: no DM list: {err}"));
         return;
      },
   };
   let found = rows
      .rows
      .iter()
      .filter_map(|row| cell_text(row.first())?.split_once(':')?.1.parse::<u64>().ok())
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.dms.extend(found));
}

fn learn_channel(json: &Value) {
   let in_guild = json
      .get("guild_id")
      .is_some_and(|guild| guild.kind() != JsonKind::Null);
   if in_guild {
      return;
   }
   if let Some(channel) = json.get("id").and_then(|id| id.unsigned()) {
      STATE.with_borrow_mut(|state| state.dms.insert(channel));
   }
}

fn on_send(text: &str, place: &Place) -> Verdict {
   let options = settings();
   if !options.warn_first || !invisible() || text.trim().is_empty() {
      return Verdict::Keep;
   }
   let Some(channel) = place.channel else {
      return Verdict::Keep;
   };
   let (is_dm, known) = STATE.with_borrow(|state| (state.dms.contains(&channel), state.confirmed));
   if known || (is_dm && options.scope == Scope::Servers) {
      return Verdict::Keep;
   }
   let at = now();
   let again = STATE.with_borrow_mut(|state| {
      let again = state.held.as_ref().is_some_and(|held| {
         held.channel == channel && held.text == text && at.saturating_sub(held.at) < CONFIRM_MS
      });
      if again {
         state.held = None;
         state.confirmed = true;
      } else {
         state.held = Some(Held {
            text: text.to_owned(),
            channel,
            at,
         });
         state.restore = Some(text.to_owned());
      }
      again
   });
   if again {
      return Verdict::Keep;
   }
   if !is_dm {
      defer(Hook::Channels.into(), channel);
   }
   toast("You are invisible. Sending shows you are active. Press Enter again to send");
   defer(Hook::Restore.into(), 0);
   Verdict::Drop
}

async fn restore() {
   sleep(RESTORE_DELAY_MS).await;
   let Some(text) = STATE.with_borrow_mut(|state| state.restore.take()) else {
      return;
   };
   if let Err(err) = insert_composer(&text) {
      write(Level::Info, &format!("invisible-guard: could not put the text back: {}", err.name()));
      toast("Your message was not sent. Type it again and press Enter to send it");
   }
}

struct InvisibleGuard;

#[velacord_sdk::plugin(
   grants: [gateway, discord_write, messages],
   settings: Options,
   tags: Hook,
   description: "While you are invisible, hides your typing and warns you before your first message gives you away",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for InvisibleGuard {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Ready, Event::Ready.name()),
         (Hook::Proto, Event::UserSettingsProtoUpdate.name()),
         (Hook::Sessions, "SESSIONS_REPLACE"),
         (Hook::ChannelCreate, Event::ChannelCreate.name()),
      ] {
         match subscribe(hook.into(), event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("invisible-guard: {event} is not followed: {err:?}")),
         }
      }
      let typing = intercept_requests(Hook::Typing.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Api::Typing.into(),
      });
      let send = hook_send(Hook::Send.into());
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.typing = Some(typing);
         state.send = Some(send);
         state.settings = Some(settings_from(&Options::load()));
      });
      load_dms().await;
      fetch_status().await;
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Ready => learn_ready(&json),
         Hook::Proto => learn_proto(&json),
         Hook::Sessions => learn_sessions(&json),
         Hook::ChannelCreate => learn_channel(&json),
         _ => {},
      }
   }

   fn discord_request(_tag: Hook, _request: Request, _body: &Body) -> RequestVerdict {
      if settings().hide_typing && invisible() {
         RequestVerdict::Drop
      } else {
         RequestVerdict::Keep
      }
   }

   fn send(_tag: Hook, text: String, place: Place) -> Verdict {
      on_send(&text, &place)
   }

   async fn deferred(tag: Hook, _id: u64) {
      match tag {
         Hook::Restore => restore().await,
         Hook::Channels => load_dms().await,
         _ => {},
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.settings = Some(settings_from(&options)));
   }
}
