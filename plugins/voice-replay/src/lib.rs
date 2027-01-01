use velacord_sdk::{
   Hold,
   Spot,
   Tree,
   Trouble,
   app,
   desktop,
   desktop::Hotkey,
   events,
   events::{
      Heard,
      Only,
   },
   menus::Choice,
   options,
   options::Value,
   replay,
   screen,
   screen::{
      Dialog,
      DialogSize,
      Fixed,
      Fixture,
      Shown,
      Slot,
   },
   store,
   view::{
      Align,
      Button,
      ButtonLook,
      Check,
      Gap,
      Lettering,
      Node,
      Offer,
      Part,
      Pick,
      Stack,
      Touch,
      Words,
   },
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

velacord_sdk::options! {
   length = one_of Length {
      Quarter as "15" "15 seconds",
      *Half as "30" "30 seconds",
      One as "60" "1 minute",
      Two as "120" "2 minutes",
      Five as "300" "5 minutes",
   },
      "How much to keep",
      "The button beside Mute changes this too";

   own_voice = switch(on),
      "My own voice too",
      "Also keeps your microphone while you aren't muted. With push to talk your own voice is always left out";

   hotkey = line("Control+Alt+R"),
      "Hotkey",
      "Saves the last seconds. Works everywhere, also in games. Format like Control+Alt+R or Shift+F9; leave empty to turn it off";
}

struct Window {
   status:   Node,
   save:     Node,
   files:    Node,
   _parts:   Vec<Node>,
   _mounted: Shown,
}

#[derive(Default)]
struct State {
   window:  Option<Window>,
   in_call: bool,
   muted:   bool,
   keeping: bool,
}

velacord_sdk::memory! {
   static BUTTON: Fixture = Fixture::new(Slot::AccountActions, Hook::Open as u32);
   KEYS: Option<Hotkey>;
   STATE: State;
   BUSY: Cell<bool>;
}

fn agreed() -> bool {
   store::read(AGREED).as_deref() == Some(YES)
}

fn was_asked() -> bool {
   store::read(AGREED).is_some()
}

fn warn(text: &str) {
   app::warn(&format!("voice-replay: {text}"));
}

fn button_look(keeping: bool) -> Part {
   Part::from(
      Button::new("Voice Replay", ButtonLook::Symbol)
         .drawn(REPLAY)
         .lit(keeping),
   )
}

fn save_look(keeping: bool) -> Part {
   Part::from(Button::new("Save now", ButtonLook::Main).locked(!keeping))
}

fn status_text(keeping: bool) -> String {
   if keeping {
      let label = Options::load().length.label();
      return format!("Keeping the last {label} of this call in memory.");
   }
   "Not keeping anything. It starts when you join a voice channel, or when you mute or unmute in \
    one."
      .to_owned()
}

fn text(value: String, style: Lettering) -> Part {
   Part::from(Words::new(value, style))
}

fn files_text() -> Part {
   let options = Options::load();
   let hotkey = options.hotkey.trim();
   let folder = replay::folder();
   text(
      if hotkey.is_empty() {
         format!("Saved files go to {folder}.")
      } else {
         format!("Saved files go to {folder}. {hotkey} saves too, also in games.")
      },
      Lettering::Quiet,
   )
}

fn redraw() {
   STATE.with_borrow(|state| {
      BUTTON.draw(|| button_look(state.keeping));
      let mut drawn = Vec::new();
      if let Some(window) = &state.window {
         drawn.push(
            window
               .status
               .change(&text(status_text(state.keeping), Lettering::Normal)),
         );
         drawn.push(window.save.change(&save_look(state.keeping)));
         drawn.push(window.files.change(&files_text()));
      }
      for err in drawn.into_iter().filter_map(Result::err) {
         warn(&format!("drawing: {}", err.name()));
      }
   });
}

fn stack(gap: Gap, align: Align) -> Stack {
   Stack::new(gap, align)
}

fn open_window() -> Result<(), Trouble> {
   let keeping = STATE.with_borrow(|state| state.keeping);
   let options = Options::load();
   let part = |component: &Part| Node::new(Hook::Part.into(), component);
   let root = Node::new(
      Hook::Window.into(),
      &Part::Column(stack(Gap::Medium, Align::Stretch)),
   )?;
   let status = part(&text(status_text(keeping), Lettering::Normal))?;
   let heading = part(&text("How much to keep".to_owned(), Lettering::Label))?;
   let length = Node::new(
      Hook::Length.into(),
      &Part::Segments(Pick {
         offers: Length::ALL
            .iter()
            .map(|length| {
               Offer {
                  value: length.seconds().to_string(),
                  label: length.short().to_owned(),
               }
            })
            .collect(),
         chosen: Some(options.length.seconds().to_string()),
      }),
   )?;
   let own = Node::new(
      Hook::OwnVoice.into(),
      &Part::Toggle(Check {
         label: "My own voice too".to_owned(),
         on:    options.own_voice,
      }),
   )?;
   let files = part(&files_text())?;
   let pick = Node::new(
      Hook::Folder.into(),
      &Part::from(Button::new("Choose folder", ButtonLook::Second)),
   )?;
   let folder = part(&Part::Row(stack(Gap::Small, Align::Start)))?;
   folder.put(&pick, None);
   let notice = part(&text(
      "Nobody in the call is told. Ask them before you record.".to_owned(),
      Lettering::Quiet,
   ))?;
   for node in [&status, &heading, &length, &own, &files, &folder, &notice] {
      root.put(node, None);
   }
   let footer = part(&Part::Row(stack(Gap::Small, Align::End)))?;
   let off = Node::new(
      Hook::Off.into(),
      &Part::from(Button::new("Turn off", ButtonLook::Second)),
   )?;
   let save = Node::new(Hook::Save.into(), &save_look(keeping))?;
   footer.put(&off, None);
   footer.put(&save, None);
   let mounted = screen::open_dialog(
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
         _parts: vec![
            root, heading, length, own, pick, folder, notice, off, footer,
         ],
         _mounted: mounted,
      });
   });
   Ok(())
}

async fn ask() -> bool {
   let row = |label: &str| Choice::new(label);
   let picked = screen::ask(
      Some("Turn on Voice Replay?".to_owned()),
      Some(
         "It keeps the last seconds of your calls in memory and only makes a file when you \
          save.\n\nNobody in the call is told. In many countries you need their okay first, so \
          ask them before you record."
            .to_owned(),
      ),
      vec![row("Turn on, I'll ask them"), row("Not now")],
   )
   .await;
   if picked != Some(0) {
      if let Err(err) = store::write(AGREED, NO) {
         warn(&format!("saving the answer: {}", err.name()));
      }
      return false;
   }
   if let Err(err) = store::write(AGREED, YES) {
      warn(&format!("saving the answer: {}", err.name()));
      screen::toast("Voice Replay couldn't save your answer");
      return false;
   }
   if !STATE.with_borrow(|state| state.in_call) {
      screen::toast(
         "Voice Replay is on. If you are already in a call, mute and unmute once so it starts.",
      );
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
         if let Err(err) =
            replay::begin(options.length.seconds(), options.own_voice && !muted).await
         {
            warn(&format!("starting: {}", err.name()));
            screen::toast(match err {
               Trouble::OtherSystem => "Voice Replay only works on Windows",
               Trouble::Busy => "Another plugin is already recording",
               _ => "Voice Replay couldn't start",
            });
            STATE.with_borrow_mut(|state| state.in_call = false);
            break;
         }
      } else {
         replay::end().await;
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
   replay::with_microphone(own_voice && !muted);
}

async fn start_over() {
   if !STATE.with_borrow(|state| state.keeping) {
      redraw();
      return;
   }
   replay::end().await;
   STATE.with_borrow_mut(|state| state.keeping = false);
   follow_call().await;
}

async fn make_inactive() {
   if let Err(err) = store::write(AGREED, NO) {
      warn(&format!("turning off: {}", err.name()));
      screen::toast("Voice Replay couldn't turn off. Turn the plugin off instead.");
      return;
   }
   STATE.with_borrow_mut(|state| state.window = None);
   follow_call().await;
   screen::toast("Voice Replay is off. Press its button beside Mute to turn it on again.");
}

async fn save() {
   if !agreed() {
      screen::toast("Voice Replay is off. Press its button beside Mute to turn it on.");
      return;
   }
   if !STATE.with_borrow(|state| state.keeping) {
      screen::toast("Voice Replay needs you in a voice channel");
      return;
   }
   match replay::keep().await {
      Ok(file) => screen::toast(&format!("Saved: {file}")),
      Err(Trouble::NotReady) => screen::toast("Voice Replay: nothing to save yet"),
      Err(err) => {
         warn(&format!("saving: {}", err.name()));
         screen::toast("Voice Replay couldn't save the file");
      },
   }
}

async fn choose_folder() {
   if let Err(err) = replay::pick_folder().await {
      warn(&format!("folder: {}", err.name()));
      screen::toast("Voice Replay couldn't use that folder");
   }
   redraw();
}

fn apply_hotkey(options: &Options) {
   let hook = Hook::Hotkey;
   let bound = screen::bind(
      &KEYS,
      &options.hotkey,
      |_| true,
      |keys| desktop::add_hotkey(hook, keys),
   );
   if bound.failed() {
      screen::toast(&format!(
         "Voice Replay can't use the hotkey {}",
         options.hotkey.trim()
      ));
   }
}

fn read_voice(state: &Tree) -> Option<(bool, bool)> {
   let user = state.id("user_id");
   if user.is_none() || user != app::me() {
      return None;
   }
   let in_call = state.channel().is_some();
   let muted = ["self_mute", "mute", "self_deaf", "deaf", "suppress"]
      .into_iter()
      .any(|key| state.field(key).and_then(|flag| flag.as_truth()) == Some(true));
   Some((in_call, muted))
}

fn put(key: &str, value: &Value) {
   if !options::change(key, value) {
      warn(&format!("couldn't save {key}"));
      screen::toast("Voice Replay couldn't save this setting");
   }
}

struct VoiceReplay;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   platform: "windows-x86_64",
   enabled: false,
   description: "Saves the last seconds of your voice call as a sound file, with the button beside Mute or a hotkey that also works in games",
   warning: "Keeps the last 30 seconds of your calls in memory (15 seconds to 5 minutes, you pick): everything Discord plays and your microphone while you aren't muted (never with push to talk). It makes a file only when you save, in your Music folder or a folder you pick. Leaving the call clears the memory. Nothing is sent anywhere. Nobody in the call is told, and in many countries you need their okay first",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for VoiceReplay {
   async fn start() -> Result<(), String> {
      for (tag, event) in [
         (Hook::Voice, events::Event::VoiceStateUpdate),
         (Hook::Ready, events::Event::Ready),
      ] {
         events::listen(tag, event, Only::ALL).needed(event.name())?;
      }
      BUTTON.show(true, || button_look(false));
      apply_hotkey(&Options::load());
      if !was_asked() {
         app::later(Hook::Ask, 0);
      }
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Ask && ask().await {
         follow_call().await;
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let next = match tag {
         Hook::Ready => Some((false, false)),
         Hook::Voice => read_voice(payload),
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

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| state.in_call = false);
      follow_call().await;
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Hotkey | Hook::Save, Touch::Pressed) => save().await,
         (Hook::Open, Touch::Pressed) => {
            if !agreed() {
               if ask().await {
                  follow_call().await;
               }
               return;
            }
            if let Err(err) = open_window() {
               warn(&format!("window: {}", err.name()));
               screen::toast("Voice Replay couldn't open its window");
            }
         },
         (Hook::Off, Touch::Pressed) => make_inactive().await,
         (Hook::Folder, Touch::Pressed) => choose_folder().await,
         (Hook::Length, Touch::Typed(picked)) => put(LENGTH, &Value::Text(picked)),
         (Hook::OwnVoice, Touch::Switched(on)) => put(OWN_VOICE, &Value::Switch(on)),
         (Hook::Window, Touch::Closed) => STATE.with_borrow_mut(|state| state.window = None),
         _ => {},
      }
   }

   async fn changed(key: OptionsKey, _options: Options) {
      match key {
         OptionsKey::Length => start_over().await,
         OptionsKey::OwnVoice => follow_microphone(),
         OptionsKey::Hotkey => apply_hotkey(&Options::load()),
      }
   }
}
