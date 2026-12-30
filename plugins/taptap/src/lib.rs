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

const TAPPED_TWICE: u32 = 1;

impl Modifier {
   const fn tap(self) -> Tap {
      match self {
         Self::None => Tap::Two,
         Self::Ctrl => Tap::TwoWithCtrl,
         Self::Shift => Tap::TwoWithShift,
      }
   }
}

velacord_sdk::options! {
   reply = switch(on),
      "Reply with a double-tap",
      "A double-tap on a message starts a reply to it";

   edit_own = switch(on),
      "Change your own messages",
      "A double-tap on a message you wrote opens the editor. When off, it starts a reply like on any other message";

   modifier = one_of Modifier {
      *None "None",
      Ctrl "Ctrl",
      Shift "Shift",
   },
      "Required modifier",
      "Only react while this key is held down during the double-click. Works on computers, and on a Mac Ctrl means Command";
}

velacord_sdk::memory! {
   LISTENER: Option<chat::Watch>;
}

fn listen(modifier: Modifier) -> Result<(), Trouble> {
   LISTENER.set(None);
   let listener = match chat::watch_taps(TAPPED_TWICE, modifier.tap()) {
      Err(Trouble::OtherSystem) => chat::watch_taps(TAPPED_TWICE, Tap::Two)?,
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
