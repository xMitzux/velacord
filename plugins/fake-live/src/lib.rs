use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Trouble,
   app::{
      self,
      Os,
   },
   desktop::{
      self,
      Hotkey,
      TextScreen,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   screen::{
      self,
      Keys,
   },
   view::Touch,
};

const STREAM_CREATE: &str = "STREAM_CREATE";
const STREAM_DELETE: &str = "STREAM_DELETE";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Toggle,
   Gateway,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "text",
      title = "Text",
      about = "What viewers see when they open your FakeLive.",
      usual = "Nice try 😏"
   )]
   text:   String,
   #[option(
      key = "hotkey",
      title = "Hotkey",
      about = "Hotkey to start / stop FakeLive in your voice channel. Works everywhere, also in games. Format like Control+Alt+L or Shift+F9; leave empty to turn it off.",
      usual = "Control+Alt+L"
   )]
   hotkey: String,
}

#[derive(Default)]
struct State {
   hooks:     Vec<Listener>,
   hotkey:    Option<Hotkey>,
   stream:    Option<TextScreen>,
   own_key:   Option<String>,
   streaming: Option<String>,
   voice:     Option<Option<u64>>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn is_own_stream(key: &str) -> bool {
   app::me().is_some_and(|me| key.ends_with(&format!(":{me}")))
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
      screen::toast("Join a voice channel first");
      return;
   }
   if streaming {
      screen::toast("You're already streaming");
      return;
   }
   match desktop::show_text(&Options::load().text) {
      Ok(stream) => {
         STATE.with_borrow_mut(|state| {
            state.own_key = None;
            state.stream = Some(stream);
         });
         screen::toast("FakeLive is on");
      },
      Err(err) => {
         app::warn(&format!("FakeLive failed: {}", err.name()));
         screen::toast(match err {
            _ if !on_windows() => "FakeLive only works on Windows",
            Trouble::OtherBuild => "FakeLive isn't available in this Discord version yet",
            Trouble::NotAllowed if voice.is_some() => {
               "Discord didn't start FakeLive. Try again in a moment"
            },
            Trouble::NotAllowed => "Join a voice channel first",
            _ => "FakeLive couldn't open the window it streams",
         });
      },
   }
}

fn on_windows() -> bool {
   matches!(app::system(), Os::Windows)
}

fn parse_hotkey(text: &str) -> Option<Keys> {
   let mut shortcut = Keys {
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
   match parse_hotkey(accelerator).map(|shortcut| desktop::add_hotkey(Hook::Toggle, &shortcut)) {
      Some(Ok(held)) => STATE.with_borrow_mut(|state| state.hotkey = Some(held)),
      Some(Err(err)) => {
         app::note(&format!("hotkey {accelerator}: {}", err.name()));
         screen::toast(&format!("FakeLive hotkey not available: {accelerator}"));
      },
      None => screen::toast(&format!("FakeLive hotkey not available: {accelerator}")),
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
            stream.use_key(&key);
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

fn on_voice(payload: &Heard) {
   let json = payload;
   let user = json.id("user_id");
   if user.is_none() || user != app::me() {
      return;
   }
   let channel = json.id("channel_id");
   STATE.with_borrow_mut(|state| state.voice = Some(channel));
}

struct FakeLive;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   platform: "desktop",
   warning: "While it is on, others see you streaming, but they only see your text. The hotkey works in all apps, also in games, and is active right after you install the plugin",
   description: "Go live in your voice channel without sharing anything: everyone sees you streaming, but whoever opens the stream only sees your own text. Start and stop with a global hotkey that also works in games. Windows only.",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for FakeLive {
   async fn start() -> Result<(), String> {
      if !on_windows() {
         screen::toast("FakeLive only works on Windows");
         return Ok(());
      }
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in [
         STREAM_CREATE,
         STREAM_DELETE,
         events::Event::VoiceStateUpdate.name(),
         events::Event::Ready.name(),
      ] {
         match events::listen(Hook::Gateway, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::warn(&format!("{event} is not tracked: {err:?}")),
         }
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      apply_hotkey(&Options::load());
      Ok(())
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      if tag == Hook::Toggle && matches!(event, Touch::Pressed) {
         toggle();
      }
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let event = payload.name.clone();
      if event == events::Event::Ready.name() {
         STATE.with_borrow_mut(|state| {
            state.voice = None;
            state.streaming = None;
         });
         return;
      }
      if event == events::Event::VoiceStateUpdate.name() {
         on_voice(payload);
         return;
      }
      if let Some(key) = payload.text("stream_key") {
         on_stream(&event, key);
      }
   }

   async fn changed(key: OptionsKey, options: Options) {
      if matches!(key, OptionsKey::Hotkey) {
         apply_hotkey(&options);
      }
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| {
         stream_ended(state);
         state.voice = None;
         state.streaming = None;
      });
   }
}
