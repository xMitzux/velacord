use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Spot,
   Trouble,
   app,
   screen::{
      self,
      Keys,
      Shown,
      Slot,
   },
   store,
   tweaks::{
      self,
      Kept,
      Tweak,
   },
   view::{
      Button,
      ButtonLook,
      Node,
      Part,
      Touch,
   },
};

const SAVED: &str = "collapsed";
const TOGGLE: u32 = 1;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "button",
      title = "Button in the channel header",
      about = "A button next to the member list button that hides or shows the channel list",
      usual = true
   )]
   button:   bool,
   #[option(
      key = "shortcut",
      title = "Toggle with Ctrl+Shift+B",
      about = "The keys hide or show the channel list while the Discord window is in front",
      usual = true
   )]
   shortcut: bool,
   #[option(
      key = "remember",
      title = "Stay collapsed after a restart",
      about = "Discord opens with the channel list the way you left it",
      usual = true
   )]
   remember: bool,
}

struct HeaderButton {
   node:     Node,
   _mounted: Shown,
}

impl HeaderButton {
   fn place(collapsed: bool) -> Result<Self, Trouble> {
      let node = Node::new(TOGGLE, &face(collapsed))?;
      let mounted = screen::place(Slot::HeaderActions, &node)?;
      Ok(Self {
         node,
         _mounted: mounted,
      })
   }
}

#[derive(Default)]
struct State {
   collapsed: Option<Kept>,
   button:    Option<HeaderButton>,
   keys:      Option<Shown>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn face(collapsed: bool) -> Part {
   let (label, icon) = if collapsed {
      ("Show Channel List", "ChannelListPlus")
   } else {
      ("Hide Channel List", "ChannelListMinus")
   };
   Part::Button(Button {
      label:    label.to_owned(),
      icon:     Some(Icon::Named(icon.to_owned())),
      look:     ButtonLook::Symbol,
      active:   collapsed,
      disabled: false,
   })
}

fn warn(what: &str, err: Trouble) {
   app::warn(&format!("{what}: {}", err.name()));
}

fn save(remember: bool) {
   if !remember {
      store::forget(SAVED);
      return;
   }
   let collapsed = STATE.with_borrow(|state| state.collapsed.is_some());
   if let Err(err) = store::write(SAVED, if collapsed { "true" } else { "false" }) {
      app::warn(&format!(
         "the channel list's state can't be saved: {}",
         err.name()
      ));
   }
}

fn collapse(on: bool) -> Result<(), Trouble> {
   let held = if on {
      Some(tweaks::take(Tweak::CollapseChannels)?)
   } else {
      None
   };
   STATE.with_borrow_mut(|state| {
      state.collapsed = held;
      if let Some(button) = &state.button
         && let Err(err) = button.node.change(&face(on))
      {
         warn("the header button can't change", err);
      }
   });
   Ok(())
}

fn place_controls(options: &Options) {
   STATE.with_borrow_mut(|state| {
      if !options.button {
         state.button = None;
      } else if state.button.is_none() {
         match HeaderButton::place(state.collapsed.is_some()) {
            Ok(button) => state.button = Some(button),
            Err(err) => warn("the header button can't be shown", err),
         }
      }
      if !options.shortcut {
         state.keys = None;
      } else if state.keys.is_none() {
         let keys = screen::shortcut(TOGGLE, &Keys {
            key:   "b".to_owned(),
            ctrl:  true,
            shift: true,
            alt:   false,
         });
         match keys {
            Ok(keys) => state.keys = Some(keys),
            Err(err) => warn("Ctrl+Shift+B can't be used", err),
         }
      }
   });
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
      let on = STATE.with_borrow(|state| state.collapsed.is_none());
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
