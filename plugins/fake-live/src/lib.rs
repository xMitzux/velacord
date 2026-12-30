use velacord_sdk::{
   Spot,
   Trouble,
   app,
   app::Os,
   desktop,
   desktop::{
      Hotkey,
      TextScreen,
   },
   events,
   events::Heard,
   screen,
   view::Touch,
};

const STREAM_CREATE: &str = "STREAM_CREATE";
const STREAM_DELETE: &str = "STREAM_DELETE";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Toggle,
   Gateway,
}

velacord_sdk::options! {
   text = line("Nice try 😏"),
      "Text",
      "What viewers see when they open your FakeLive.";

   hotkey = line("Control+Alt+L"),
      "Hotkey",
      "Hotkey to start / stop FakeLive in your voice channel. Works everywhere, also in games. Format like Control+Alt+L or Shift+F9; leave empty to turn it off.";
}

#[derive(Default)]
struct State {
   stream:    Option<TextScreen>,
   own_key:   Option<String>,
   streaming: Option<String>,
   voice:     Option<Option<u64>>,
}

velacord_sdk::memory! {
   KEYS: Option<Hotkey>;
   STATE: State;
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
      screen::toast("You need to be in a voice channel for this");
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
            Trouble::NotAllowed => "You need to be in a voice channel for this",
            _ => "FakeLive couldn't open the window it streams",
         });
      },
   }
}

fn on_windows() -> bool {
   matches!(app::system(), Os::Windows)
}

fn apply_hotkey(options: &Options) {
   let hook = Hook::Toggle;
   let bound = screen::bind(
      &KEYS,
      &options.hotkey,
      |_| true,
      |keys| desktop::add_hotkey(hook, keys),
   );
   if bound.failed() {
      screen::toast(&format!(
         "FakeLive can't use the hotkey {}",
         options.hotkey.trim()
      ));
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
      events::watch([
         (Hook::Gateway, STREAM_CREATE),
         (Hook::Gateway, STREAM_DELETE),
         (Hook::Gateway, events::Event::VoiceStateUpdate.name()),
         (Hook::Gateway, events::Event::Ready.name()),
      ]);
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
