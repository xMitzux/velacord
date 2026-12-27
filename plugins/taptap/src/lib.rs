use std::cell::RefCell;

use velacord::plugin::{
   entities::Message,
   host::current_user,
   log::{
      Level,
      write,
   },
   ui::{
      Gesture,
      Mounted,
      TapModifier,
      UiError,
      add_double_tap,
      add_double_tap_with_modifier,
   },
};

const DOUBLE_TAP: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Modifier {
   #[choice(value = "none", label = "None")]
   None,
   #[choice(value = "ctrl", label = "Ctrl")]
   Ctrl,
   #[choice(value = "shift", label = "Shift")]
   Shift,
}

impl Modifier {
   const fn key(self) -> Option<TapModifier> {
      match self {
         Self::None => None,
         Self::Ctrl => Some(TapModifier::Ctrl),
         Self::Shift => Some(TapModifier::Shift),
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "reply",
      title = "Double-tap to reply",
      description = "A double-tap on a message starts a reply to it",
      default = true
   )]
   reply:    bool,
   #[setting(
      key = "editOwn",
      title = "Edit own messages",
      description = "A double-tap on a message you wrote opens the editor. When off, it starts a reply like on any other message",
      default = true
   )]
   edit_own: bool,
   #[setting(
      key = "modifier",
      title = "Required modifier",
      description = "Only react while this key is held down during the double-click. Works on computers, and on a Mac Ctrl means Command",
      default = Modifier::None
   )]
   modifier: Modifier,
}

thread_local! {
   static LISTENER: RefCell<Option<Mounted>> = const { RefCell::new(None) };
}

fn listen(modifier: Modifier) -> Result<(), UiError> {
   LISTENER.set(None);
   let listener = match modifier.key() {
      None => add_double_tap(DOUBLE_TAP)?,
      Some(key) => match add_double_tap_with_modifier(DOUBLE_TAP, Some(key)) {
         Err(UiError::NotOnThisPlatform) => add_double_tap(DOUBLE_TAP)?,
         added => added?,
      },
   };
   LISTENER.set(Some(listener));
   Ok(())
}

fn wrote_it_myself(message: &Message) -> bool {
   let author = message.author().and_then(|author| author.id());
   author.is_some() && author == current_user()
}

struct TapTap;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Double-tap a message to answer it, or one of your own to change it",
   version: "1.2.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for TapTap {
   async fn init() -> Result<(), String> {
      listen(Options::load().modifier)
         .map_err(|err| format!("Double-taps on messages can't be noticed here: {}", err.name()))
   }

   fn double_tapped(_tag: u32, message: &Message) -> Option<Gesture> {
      let options = Options::load();
      if options.edit_own && wrote_it_myself(message) {
         return Some(Gesture::Edit);
      }
      options.reply.then_some(Gesture::Reply)
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      if key != OptionsKey::Modifier {
         return;
      }
      if let Err(err) = listen(options.modifier) {
         write(
            Level::Warn,
            &format!("double-taps stopped after changing the key: {}", err.name()),
         );
      }
   }
}
