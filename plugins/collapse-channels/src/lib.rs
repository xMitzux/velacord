use velacord_sdk::{
   Spot,
   Trouble,
   app,
   screen,
   screen::{
      Fixed,
      Fixture,
      Shown,
      Slot,
   },
   store,
   tweaks,
   tweaks::{
      Kept,
      Tweak,
   },
   view::{
      Button,
      ButtonLook,
      Part,
      Touch,
   },
};

const SAVED: &str = "collapsed";
const TOGGLE: u32 = 1;

velacord_sdk::options! {
   button = switch(on),
      "Button above the chat",
      "A button next to the member list button that hides or shows the channel list";

   shortcut = switch(on),
      "Ctrl+Shift+B folds and unfolds",
      "The keys hide or show the channel list while the Discord window is in front";

   remember = switch(on),
      "Remember it for the next start",
      "Discord opens with the channel list the way you left it";
}

velacord_sdk::memory! {
   static BUTTON: Fixture = Fixture::new(Slot::HeaderActions, TOGGLE);
   KEYS: Option<Shown>;
   COLLAPSED: Option<Kept>;
}

fn face(collapsed: bool) -> Part {
   let (label, icon) = if collapsed {
      ("Open the Channel List", "ChannelListPlus")
   } else {
      ("Close the Channel List", "ChannelListMinus")
   };
   Part::from(
      Button::new(label, ButtonLook::Symbol)
         .named(icon)
         .lit(collapsed),
   )
}

fn warn(what: &str, err: Trouble) {
   app::warn(&format!("{what}: {}", err.name()));
}

fn save(remember: bool) {
   if !remember {
      store::forget(SAVED);
      return;
   }
   let collapsed = COLLAPSED.with_borrow(Option::is_some);
   if let Err(err) = store::write(SAVED, if collapsed { "true" } else { "false" }) {
      app::warn(&format!(
         "the channel list's state can't be saved: {}",
         err.name()
      ));
   }
}

fn collapse(on: bool) -> Result<(), Trouble> {
   let held = on.then(|| tweaks::take(Tweak::CollapseChannels));
   COLLAPSED.set(held.transpose()?);
   BUTTON.draw(|| face(on));
   Ok(())
}

fn place_controls(options: &Options) {
   BUTTON.show(options.button, || {
      face(COLLAPSED.with_borrow(Option::is_some))
   });
   screen::hold_shortcut(&KEYS, options.shortcut, TOGGLE, "Ctrl+Shift+B");
}

struct CollapseChannels;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Folds the channel list away so only the server icons stay, with a button in the header or Ctrl+Shift+B",
   version: "0.2.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CollapseChannels {
   async fn start() -> Result<(), String> {
      let options = Options::load();
      let was_collapsed = store::read(SAVED).is_some_and(|saved| saved.trim() == "true");
      if options.remember
         && was_collapsed
         && let Err(err) = collapse(true)
      {
         warn("the channel list can't be hidden", err);
      }
      place_controls(&options);
      Ok(())
   }

   async fn touched(_tag: u32, event: Touch, _place: Spot) {
      if !matches!(event, Touch::Pressed) {
         return;
      }
      let on = COLLAPSED.with_borrow(Option::is_none);
      if let Err(err) = collapse(on) {
         warn("the channel list can't be hidden", err);
         screen::toast("The channel list can't be hidden in this Discord version");
         return;
      }
      save(Options::load().remember);
   }

   async fn changed(key: OptionsKey, options: Options) {
      if key == OptionsKey::Remember {
         save(options.remember);
      } else {
         place_controls(&options);
      }
   }
}
