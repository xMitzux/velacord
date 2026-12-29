use std::cell::RefCell;

use velacord_sdk::{
   Message,
   Trouble,
   app,
   chat::{
      self,
      Gesture,
      Tap,
   },
};

const DOUBLE_TAP: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Modifier {
   #[offer(value = "none", label = "None")]
   None,
   #[offer(value = "ctrl", label = "Ctrl")]
   Ctrl,
   #[offer(value = "shift", label = "Shift")]
   Shift,
}

impl Modifier {
   const fn tap(self) -> Tap {
      match self {
         Self::None => Tap::Two,
         Self::Ctrl => Tap::TwoWithCtrl,
         Self::Shift => Tap::TwoWithShift,
      }
   }
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "reply",
      title = "Double-tap to reply",
      about = "A double-tap on a message starts a reply to it",
      usual = true
   )]
   reply:    bool,
   #[option(
      key = "editOwn",
      title = "Edit own messages",
      about = "A double-tap on a message you wrote opens the editor. When off, it starts a reply like on any other message",
      usual = true
   )]
   edit_own: bool,
   #[option(
      key = "modifier",
      title = "Required modifier",
      about = "Only react while this key is held down during the double-click. Works on computers, and on a Mac Ctrl means Command",
      usual = Modifier::None
   )]
   modifier: Modifier,
}

thread_local! {
   static LISTENER: RefCell<Option<chat::Watch>> = const { RefCell::new(None) };
}

fn listen(modifier: Modifier) -> Result<(), Trouble> {
   LISTENER.set(None);
   let listener = match chat::watch_taps(DOUBLE_TAP, modifier.tap()) {
      Err(Trouble::OtherSystem) => chat::watch_taps(DOUBLE_TAP, Tap::Two)?,
      added => added?,
   };
   LISTENER.set(Some(listener));
   Ok(())
}

fn wrote_it_myself(message: &Message) -> bool {
   let author = message.author();
   author.is_some() && author == app::me()
}

struct TapTap;

#[velacord_sdk::plugin(
   options: Options,
   description: "Double-tap a message to answer it, or one of your own to change it",
   version: "1.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for TapTap {
   async fn start() -> Result<(), String> {
      listen(Options::load().modifier).map_err(|err| {
         format!(
            "Double-taps on messages can't be noticed here: {}",
            err.name()
         )
      })
   }

   fn tapped(_tag: u32, message: &Message) -> Option<Gesture> {
      let options = Options::load();
      if options.edit_own && wrote_it_myself(message) {
         return Some(Gesture::Edit);
      }
      options.reply.then_some(Gesture::Reply)
   }

   async fn changed(key: OptionsKey, options: Options) {
      if key != OptionsKey::Modifier {
         return;
      }
      if let Err(err) = listen(options.modifier) {
         app::warn(&format!(
            "double-taps stopped after changing the key: {}",
            err.name()
         ));
      }
   }
}
