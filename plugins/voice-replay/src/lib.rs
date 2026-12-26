use std::cell::{
   Cell,
   RefCell,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
   },
   json,
   log::{
      Level,
      write,
   },
   recording::{
      self,
      RecordingError,
   },
   settings,
   storage,
   system::{
      GlobalShortcut,
      add_global_shortcut,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Align,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Dialog,
      DialogSize,
      Mounted,
      Node,
      Select,
      SelectEntry,
      Shortcut,
      Space,
      Stack,
      Text,
      TextStyle,
      Toggle,
      UiError,
      choose,
      mount,
      open_dialog,
      toast,
   },
};
use velacord_sdk::{
   Event as GatewayEvent,
   Slot,
};

const LENGTH: &str = "length";
const OWN_VOICE: &str = "ownVoice";
const AGREED: &str = "agreed";
const YES: &str = "true";
const NO: &str = "false";
const REPLAY: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 12a8 8 0 1 0 2.6-5.9"/><path d="M4 3.5V8h4.5"/><path d="M9.5 10.5v3M12 9v6M14.5 10.5v3"/></svg>"#;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
   Ready,
   Hotkey,
   Open,
   Window,
   Length,
   OwnVoice,
   Save,
   Off,
   Folder,
   Part,
   Ask,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Length {
   #[choice(value = "15", label = "15 seconds")]
   Quarter,
   #[choice(value = "30", label = "30 seconds")]
   Half,
   #[choice(value = "60", label = "1 minute")]
   One,
   #[choice(value = "120", label = "2 minutes")]
   Two,
   #[choice(value = "300", label = "5 minutes")]
   Five,
}

impl Length {
   const ALL: [Self; 5] = [Self::Quarter, Self::Half, Self::One, Self::Two, Self::Five];

   const fn seconds(self) -> u32 {
      match self {
         Self::Quarter => 15,
         Self::Half => 30,
         Self::One => 60,
         Self::Two => 120,
         Self::Five => 300,
      }
   }

   const fn short(self) -> &'static str {
      match self {
         Self::Quarter => "15\u{a0}s",
         Self::Half => "30\u{a0}s",
         Self::One => "1\u{a0}min",
         Self::Two => "2\u{a0}min",
         Self::Five => "5\u{a0}min",
      }
   }

   const fn label(self) -> &'static str {
      match self {
         Self::Quarter => "15 seconds",
         Self::Half => "30 seconds",
         Self::One => "1 minute",
         Self::Two => "2 minutes",
         Self::Five => "5 minutes",
      }
   }
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "length",
      title = "How much to keep",
      description = "The button beside Mute changes this too",
      default = Length::Half
   )]
   length:    Length,
   #[setting(
      key = "ownVoice",
      title = "My own voice too",
      description = "Also keeps your microphone while you aren't muted. With push to talk your own voice is always left out",
      default = true
   )]
   own_voice: bool,
   #[setting(
      key = "hotkey",
      title = "Hotkey",
      description = "Saves the last seconds. Works everywhere, also in games. Format like Control+Alt+R or Shift+F9; leave empty to turn it off",
      default = "Control+Alt+R"
   )]
   hotkey:    String,
}

struct Window {
   status:   Node,
   save:     Node,
   files:    Node,
   _parts:   Vec<Node>,
   _mounted: Mounted,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   hotkey:  Option<GlobalShortcut>,
   button:  Option<(Mounted, Node)>,
   window:  Option<Window>,
   in_call: bool,
   muted:   bool,
   keeping: bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static BUSY: Cell<bool> = const { Cell::new(false) };
}

fn agreed() -> bool {
   storage::get(AGREED).as_deref() == Some(YES)
}

fn warn(text: &str) {
   write(Level::Warn, &format!("voice-replay: {text}"));
}

fn button_look(keeping: bool) -> Component {
   Component::Button(Button {
      label:    "Voice Replay".to_owned(),
      icon:     Some(Icon::Svg(REPLAY.to_owned())),
      style:    ButtonStyle::Icon,
      active:   keeping,
      disabled: false,
   })
}

fn save_look(keeping: bool) -> Component {
   Component::Button(Button {
      label:    "Save now".to_owned(),
      icon:     None,
      style:    ButtonStyle::Primary,
      active:   false,
      disabled: !keeping,
   })
}

fn status_text(keeping: bool) -> String {
   if keeping {
      let label = Options::load().length.label();
      return format!("Keeping the last {label} of this call in memory.");
   }
   "Not keeping anything. It starts when you join a voice channel, or when you mute or unmute in one.".to_owned()
}

fn text(value: String, style: TextStyle) -> Component {
   Component::Text(Text {
      value,
      style,
      color: None,
   })
}

fn files_text() -> Component {
   let options = Options::load();
   let hotkey = options.hotkey.trim();
   let folder = recording::folder();
   text(
      if hotkey.is_empty() {
         format!("Saved files go to {folder}.")
      } else {
         format!("Saved files go to {folder}. {hotkey} saves too, also in games.")
      },
      TextStyle::Muted,
   )
}

fn redraw() {
   STATE.with_borrow(|state| {
      let mut drawn = Vec::new();
      if let Some((_, button)) = &state.button {
         drawn.push(button.update(&button_look(state.keeping)));
      }
      if let Some(window) = &state.window {
         drawn.push(window.status.update(&text(status_text(state.keeping), TextStyle::Body)));
         drawn.push(window.save.update(&save_look(state.keeping)));
         drawn.push(window.files.update(&files_text()));
      }
      for err in drawn.into_iter().filter_map(Result::err) {
         warn(&format!("drawing: {}", err.name()));
      }
   });
}

fn show_button() {
   let made = Node::create(Hook::Open.into(), &button_look(false))
      .and_then(|node| Ok((mount(Slot::AccountActions.name(), &node)?, node)));
   match made {
      Ok(button) => STATE.with_borrow_mut(|state| state.button = Some(button)),
      Err(err) => warn(&format!("no button beside Mute: {}", err.name())),
   }
}

fn stack(gap: Space, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wrap: false,
   }
}

fn open_window() -> Result<(), UiError> {
   let keeping = STATE.with_borrow(|state| state.keeping);
   let options = Options::load();
   let part = |component: &Component| Node::create(Hook::Part.into(), component);
   let root = Node::create(Hook::Window.into(), &Component::Column(stack(Space::Md, Align::Stretch)))?;
   let status = part(&text(status_text(keeping), TextStyle::Body))?;
   let heading = part(&text("How much to keep".to_owned(), TextStyle::Label))?;
   let length = Node::create_segmented(Hook::Length.into(), &Select {
      entries:  Length::ALL
         .iter()
         .map(|length| {
            SelectEntry {
               value: length.seconds().to_string(),
               label: length.short().to_owned(),
            }
         })
         .collect(),
      selected: Some(options.length.seconds().to_string()),
   })?;
   let own = Node::create(
      Hook::OwnVoice.into(),
      &Component::Toggle(Toggle {
         label: "My own voice too".to_owned(),
         on:    options.own_voice,
      }),
   )?;
   let files = part(&files_text())?;
   let pick = Node::create(
      Hook::Folder.into(),
      &Component::Button(Button {
         label:    "Choose folder".to_owned(),
         icon:     None,
         style:    ButtonStyle::Secondary,
         active:   false,
         disabled: false,
      }),
   )?;
   let folder = part(&Component::Row(stack(Space::Sm, Align::Start)))?;
   folder.insert(&pick, None);
   let notice = part(&text(
      "Nobody in the call is told. Ask them before you record.".to_owned(),
      TextStyle::Muted,
   ))?;
   for node in [&status, &heading, &length, &own, &files, &folder, &notice] {
      root.insert(node, None);
   }
   let footer = part(&Component::Row(stack(Space::Sm, Align::End)))?;
   let off = Node::create(
      Hook::Off.into(),
      &Component::Button(Button {
         label:    "Turn off".to_owned(),
         icon:     None,
         style:    ButtonStyle::Secondary,
         active:   false,
         disabled: false,
      }),
   )?;
   let save = Node::create(Hook::Save.into(), &save_look(keeping))?;
   footer.insert(&off, None);
   footer.insert(&save, None);
   let mounted = open_dialog(
      &Dialog {
         title:    "Voice Replay".to_owned(),
         subtitle: None,
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )?;
   STATE.with_borrow_mut(|state| {
      state.window = Some(Window {
         status,
         save,
         files,
         _parts: vec![root, heading, length, own, pick, folder, notice, off, footer],
         _mounted: mounted,
      });
   });
   Ok(())
}

async fn ask() -> bool {
   let row = |label: &str| {
      Choice {
         label:  label.to_owned(),
         icon:   None,
         danger: false,
      }
   };
   let picked = choose(
      Some("Turn on Voice Replay?".to_owned()),
      Some(
         "It keeps the last seconds of your calls in memory and only makes a file when you save.\n\n\
          Nobody in the call is told. In many countries you need their okay first, so ask them before you record."
            .to_owned(),
      ),
      vec![row("Turn on, I'll ask them"), row("Not now")],
   )
   .await;
   if picked != Some(0) {
      return false;
   }
   if let Err(err) = storage::set(AGREED, YES) {
      warn(&format!("saving the answer: {}", err.name()));
      toast("Voice Replay couldn't save your answer");
      return false;
   }
   if !STATE.with_borrow(|state| state.in_call) {
      toast("Voice Replay is on. If you are already in a call, mute and unmute once so it starts.");
   }
   true
}

async fn follow_call() {
   if BUSY.replace(true) {
      return;
   }
   loop {
      let (wanted, keeping, muted) =
         STATE.with_borrow(|state| (state.in_call && agreed(), state.keeping, state.muted));
      if wanted == keeping {
         break;
      }
      if wanted {
         let options = Options::load();
         if let Err(err) = recording::start(options.length.seconds(), options.own_voice && !muted).await {
            warn(&format!("starting: {}", err.name()));
            toast(match err {
               RecordingError::NotOnThisPlatform => "Voice Replay only works on Windows",
               RecordingError::Busy => "Another plugin is already recording",
               _ => "Voice Replay couldn't start",
            });
            STATE.with_borrow_mut(|state| state.in_call = false);
            break;
         }
      } else {
         recording::stop().await;
      }
      STATE.with_borrow_mut(|state| state.keeping = wanted);
   }
   BUSY.set(false);
   follow_microphone();
   redraw();
}

fn follow_microphone() {
   let own_voice = Options::load().own_voice;
   let muted = STATE.with_borrow(|state| state.muted);
   recording::set_microphone(own_voice && !muted);
}

async fn start_over() {
   if !STATE.with_borrow(|state| state.keeping) {
      redraw();
      return;
   }
   recording::stop().await;
   STATE.with_borrow_mut(|state| state.keeping = false);
   follow_call().await;
}

async fn turn_off() {
   if let Err(err) = storage::set(AGREED, NO) {
      warn(&format!("turning off: {}", err.name()));
      toast("Voice Replay couldn't turn off. Turn the plugin off instead.");
      return;
   }
   STATE.with_borrow_mut(|state| state.window = None);
   follow_call().await;
   toast("Voice Replay is off. Press its button beside Mute to turn it on again.");
}

async fn save() {
   if !agreed() {
      toast("Voice Replay is off. Press its button beside Mute to turn it on.");
      return;
   }
   if !STATE.with_borrow(|state| state.keeping) {
      toast("Voice Replay: join a voice channel first");
      return;
   }
   match recording::save().await {
      Ok(file) => toast(&format!("Saved: {file}")),
      Err(RecordingError::NothingYet) => toast("Voice Replay: nothing to save yet"),
      Err(err) => {
         warn(&format!("saving: {}", err.name()));
         toast("Voice Replay couldn't save the file");
      },
   }
}

async fn choose_folder() {
   if let Err(err) = recording::choose_folder().await {
      warn(&format!("folder: {}", err.name()));
      toast("Voice Replay couldn't use that folder");
   }
   redraw();
}

fn parse_hotkey(text: &str) -> Option<Shortcut> {
   let mut shortcut = Shortcut {
      key:   String::new(),
      ctrl:  false,
      shift: false,
      alt:   false,
   };
   for part in text.split('+').map(str::trim) {
      match part.to_ascii_lowercase().as_str() {
         "" => return None,
         "ctrl" | "control" => shortcut.ctrl = true,
         "shift" => shortcut.shift = true,
         "alt" => shortcut.alt = true,
         key if shortcut.key.is_empty() => shortcut.key = key.to_owned(),
         _ => return None,
      }
   }
   (!shortcut.key.is_empty()).then_some(shortcut)
}

fn apply_hotkey() {
   STATE.with_borrow_mut(|state| state.hotkey = None);
   let options = Options::load();
   let keys = options.hotkey.trim();
   if keys.is_empty() {
      return;
   }
   let taken = parse_hotkey(keys).map(|shortcut| add_global_shortcut(Hook::Hotkey.into(), &shortcut));
   match taken {
      Some(Ok(held)) => STATE.with_borrow_mut(|state| state.hotkey = Some(held)),
      Some(Err(err)) => {
         warn(&format!("hotkey: {}", err.name()));
         toast(&format!("Voice Replay can't use the hotkey {keys}"));
      },
      None => toast(&format!("Voice Replay can't use the hotkey {keys}")),
   }
}

fn read_voice(state: &json::Value) -> Option<(bool, bool)> {
   let user = state.get("user_id")?.unsigned();
   if user.is_none() || user != current_user() {
      return None;
   }
   let in_call = state.get("channel_id").and_then(|id| id.unsigned()).is_some();
   let muted = ["self_mute", "mute", "self_deaf", "deaf", "suppress"]
      .into_iter()
      .any(|key| state.get(key).and_then(|flag| flag.boolean()) == Some(true));
   Some((in_call, muted))
}

fn put(key: &str, value: &settings::Value) {
   if !settings::set(key, value) {
      warn(&format!("saving {key} failed"));
      toast("Voice Replay couldn't save this setting");
   }
}

struct VoiceReplay;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   platform: "windows-x86_64",
   enabled: false,
   grants: [gateway, recording],
   description: "Saves the last seconds of your voice call as a sound file, with the button beside Mute or a hotkey that also works in games",
   warning: "Keeps the last 30 seconds of your calls in memory (15 seconds to 5 minutes, you pick): everything Discord plays and your microphone while you aren't muted (never with push to talk). It makes a file only when you save, in your Music folder or a folder you pick. Leaving the call clears the memory. Nothing is sent anywhere. Nobody in the call is told, and in many countries you need their okay first",
   version: "1.0.0",
   author: "Velacord",
   min_velacord: "2026.12.26",
)]
impl Plugin for VoiceReplay {
   async fn init() -> Result<(), String> {
      let mut hooks = Vec::new();
      for (tag, event) in [
         (Hook::Voice, GatewayEvent::VoiceStateUpdate),
         (Hook::Ready, GatewayEvent::Ready),
      ] {
         let anywhere = Filter {
            channel: None,
            guild:   None,
            author:  None,
         };
         hooks.push(subscribe(tag.into(), event.name(), anywhere).map_err(|err| format!("{}: {err:?}", event.name()))?);
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      show_button();
      apply_hotkey();
      if !agreed() {
         defer(Hook::Ask.into(), 0);
      }
      Ok(())
   }

   async fn deferred(tag: Hook, _id: u64) {
      if tag == Hook::Ask && ask().await {
         follow_call().await;
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let next = match tag {
         Hook::Ready => Some((false, false)),
         Hook::Voice => read_voice(&payload.json()),
         _ => None,
      };
      let Some((in_call, muted)) = next else {
         return;
      };
      STATE.with_borrow_mut(|state| {
         state.in_call = in_call;
         state.muted = muted;
      });
      follow_microphone();
      follow_call().await;
   }

   async fn account_switched(_user: u64) {
      STATE.with_borrow_mut(|state| state.in_call = false);
      follow_call().await;
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      match (tag, event) {
         (Hook::Hotkey | Hook::Save, Event::Press) => save().await,
         (Hook::Open, Event::Press) => {
            if !agreed() {
               if ask().await {
                  follow_call().await;
               }
               return;
            }
            if let Err(err) = open_window() {
               warn(&format!("window: {}", err.name()));
               toast("Voice Replay couldn't open its window");
            }
         },
         (Hook::Off, Event::Press) => turn_off().await,
         (Hook::Folder, Event::Press) => choose_folder().await,
         (Hook::Length, Event::Input(picked)) => put(LENGTH, &settings::Value::Text(picked)),
         (Hook::OwnVoice, Event::Toggled(on)) => put(OWN_VOICE, &settings::Value::Switch(on)),
         (Hook::Window, Event::Dismissed) => STATE.with_borrow_mut(|state| state.window = None),
         _ => {},
      }
   }

   async fn setting_changed(key: OptionsKey, _options: Options) {
      match key {
         OptionsKey::Length => start_over().await,
         OptionsKey::OwnVoice => follow_microphone(),
         OptionsKey::Hotkey => apply_hotkey(),
      }
   }
}
