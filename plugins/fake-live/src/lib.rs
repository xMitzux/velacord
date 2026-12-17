use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      Platform,
      current_user,
      running_on,
   },
   log::{
      Level,
      write,
   },
   system::{
      GlobalShortcut,
      StreamError,
      TextStream,
      add_global_shortcut,
      stream_text,
   },
   types::Place,
   ui::{
      Shortcut,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

const STREAM_CREATE: &str = "STREAM_CREATE";
const STREAM_DELETE: &str = "STREAM_DELETE";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Toggle,
   Gateway,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "text",
      title = "Text",
      description = "What viewers see when they open your FakeLive.",
      default = "Nice try 😏"
   )]
   text:   String,
   #[setting(
      key = "hotkey",
      title = "Hotkey",
      description = "Hotkey to start / stop FakeLive in your voice channel. Works everywhere, also in games. Format like Control+Alt+L or Shift+F9; leave empty to turn it off.",
      default = "Control+Alt+L"
   )]
   hotkey: String,
}

#[derive(Default)]
struct State {
   hooks:     Vec<Subscription>,
   hotkey:    Option<GlobalShortcut>,
   stream:    Option<TextStream>,
   own_key:   Option<String>,
   streaming: Option<String>,
   voice:     Option<Option<u64>>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn is_own_stream(key: &str) -> bool {
   current_user().is_some_and(|me| key.ends_with(&format!(":{me}")))
}

fn stream_ended(state: &mut State) {
   state.own_key = None;
   state.stream = None;
}

fn toggle() {
   let active = STATE.with_borrow_mut(|state| {
      if state.stream.is_none() {
         return false;
      }
      stream_ended(state);
      true
   });
   if active {
      return;
   }
   let (voice, streaming) = STATE.with_borrow(|state| (state.voice, state.streaming.is_some()));
   if voice == Some(None) {
      toast("Join a voice channel first");
      return;
   }
   if streaming {
      toast("You're already streaming");
      return;
   }
   match stream_text(&Options::load().text) {
      Ok(stream) => {
         STATE.with_borrow_mut(|state| {
            state.own_key = None;
            state.stream = Some(stream);
         });
         toast("FakeLive is on");
      },
      Err(err) => {
         write(Level::Warn, &format!("FakeLive failed: {}", err.name()));
         toast(match err {
            StreamError::Unavailable if !on_windows() => "FakeLive only works on Windows",
            StreamError::Unavailable => "FakeLive isn't available in this Discord version yet",
            StreamError::NoWindow => "FakeLive couldn't open the window it streams",
            StreamError::Refused if voice.is_some() => "Discord didn't start FakeLive. Try again in a moment",
            StreamError::Refused => "Join a voice channel first",
         });
      },
   }
}

fn on_windows() -> bool {
   matches!(running_on(), Platform::Windows)
}

fn parse_hotkey(text: &str) -> Option<Shortcut> {
   let mut shortcut = Shortcut {
      key:   String::new(),
      ctrl:  false,
      shift: false,
      alt:   false,
   };
   for part in text.split('+').map(str::trim) {
      if part.is_empty() {
         return None;
      }
      match part.to_ascii_lowercase().as_str() {
         "ctrl" | "control" | "commandorcontrol" | "cmdorctrl" => shortcut.ctrl = true,
         "shift" => shortcut.shift = true,
         "alt" | "option" => shortcut.alt = true,
         key if shortcut.key.is_empty() => shortcut.key = key.to_owned(),
         _ => return None,
      }
   }
   (!shortcut.key.is_empty()).then_some(shortcut)
}

fn apply_hotkey(options: &Options) {
   STATE.with_borrow_mut(|state| state.hotkey = None);
   let accelerator = options.hotkey.trim();
   if accelerator.is_empty() {
      return;
   }
   match parse_hotkey(accelerator).map(|shortcut| add_global_shortcut(Hook::Toggle.into(), &shortcut)) {
      Some(Ok(held)) => STATE.with_borrow_mut(|state| state.hotkey = Some(held)),
      Some(Err(err)) => {
         write(Level::Info, &format!("hotkey {accelerator}: {}", err.name()));
         toast(&format!("FakeLive hotkey not available: {accelerator}"));
      },
      None => toast(&format!("FakeLive hotkey not available: {accelerator}")),
   }
}

fn on_stream(event: &str, key: String) {
   if !is_own_stream(&key) {
      return;
   }
   STATE.with_borrow_mut(|state| {
      if event == STREAM_CREATE {
         state.streaming = Some(key.clone());
         if let Some(stream) = &state.stream
            && state.own_key.is_none()
         {
            stream.set_key(&key);
            state.own_key = Some(key);
         }
         return;
      }
      if state.streaming.as_deref() == Some(key.as_str()) {
         state.streaming = None;
      }
      if state.stream.is_some() {
         stream_ended(state);
      }
   });
}

fn on_voice(payload: &Payload) {
   let json = payload.json();
   let user = json.get("user_id").and_then(|id| id.unsigned());
   if user.is_none() || user != current_user() {
      return;
   }
   let channel = json.get("channel_id").and_then(|id| id.unsigned());
   STATE.with_borrow_mut(|state| state.voice = Some(channel));
}

struct FakeLive;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   platform: "desktop",
   grants: [gateway],
   warning: "While it is on, others see you streaming, but they only see your text. The hotkey works in all apps, also in games, and is active right after you install the plugin",
   description: "Go live in your voice channel without sharing anything: everyone sees you streaming, but whoever opens the stream only sees your own text. Start and stop with a global hotkey that also works in games. Windows only.",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for FakeLive {
   async fn init() -> Result<(), String> {
      if !on_windows() {
         toast("FakeLive only works on Windows");
         return Ok(());
      }
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in [
         STREAM_CREATE,
         STREAM_DELETE,
         GatewayEvent::VoiceStateUpdate.name(),
         GatewayEvent::Ready.name(),
      ] {
         match subscribe(Hook::Gateway.into(), event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Warn, &format!("{event} is not tracked: {err:?}")),
         }
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      apply_hotkey(&Options::load());
      Ok(())
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      if tag == Hook::Toggle && matches!(event, Event::Press) {
         toggle();
      }
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let event = payload.event();
      if event == GatewayEvent::Ready.name() {
         STATE.with_borrow_mut(|state| {
            state.voice = None;
            state.streaming = None;
         });
         return;
      }
      if event == GatewayEvent::VoiceStateUpdate.name() {
         on_voice(payload);
         return;
      }
      if let Some(key) = payload.json().get("stream_key").and_then(|key| key.text()) {
         on_stream(&event, key);
      }
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      if matches!(key, OptionsKey::Hotkey) {
         apply_hotkey(&options);
      }
   }

   async fn account_switched(_user: u64) {
      STATE.with_borrow_mut(|state| {
         stream_ended(state);
         state.voice = None;
         state.streaming = None;
      });
   }
}
