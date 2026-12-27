use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   log::{
      Level,
      write,
   },
   storage,
   tweaks::{
      Held,
      take,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      Shortcut,
      UiError,
      add_shortcut,
      mount,
      toast,
   },
};
use velacord_sdk::{
   Slot,
   Tweak,
};

const SAVED: &str = "collapsed";
const TOGGLE: u32 = 1;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "button",
      title = "Button in the channel header",
      description = "A button next to the member list button that hides or shows the channel list",
      default = true
   )]
   button:   bool,
   #[setting(
      key = "shortcut",
      title = "Toggle with Ctrl+Shift+B",
      description = "The keys hide or show the channel list while the Discord window is in front",
      default = true
   )]
   shortcut: bool,
   #[setting(
      key = "remember",
      title = "Stay collapsed after a restart",
      description = "Discord opens with the channel list the way you left it",
      default = true
   )]
   remember: bool,
}

struct HeaderButton {
   node:     Node,
   _mounted: Mounted,
}

impl HeaderButton {
   fn place(collapsed: bool) -> Result<Self, UiError> {
      let node = Node::create(TOGGLE, &face(collapsed))?;
      let mounted = mount(Slot::HeaderActions.name(), &node)?;
      Ok(Self {
         node,
         _mounted: mounted,
      })
   }
}

#[derive(Default)]
struct State {
   collapsed: Option<Held>,
   button:    Option<HeaderButton>,
   keys:      Option<Mounted>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn face(collapsed: bool) -> Component {
   let (label, icon) = if collapsed {
      ("Show Channel List", "ChannelListPlus")
   } else {
      ("Hide Channel List", "ChannelListMinus")
   };
   Component::Button(Button {
      label:    label.to_owned(),
      icon:     Some(Icon::Mana(icon.to_owned())),
      style:    ButtonStyle::Icon,
      active:   collapsed,
      disabled: false,
   })
}

fn warn(what: &str, err: UiError) {
   write(Level::Warn, &format!("{what}: {}", err.name()));
}

fn save(remember: bool) {
   if !remember {
      storage::delete(SAVED);
      return;
   }
   let collapsed = STATE.with_borrow(|state| state.collapsed.is_some());
   if let Err(err) = storage::set(SAVED, if collapsed { "true" } else { "false" }) {
      write(
         Level::Warn,
         &format!("the channel list's state can't be saved: {}", err.name()),
      );
   }
}

fn collapse(on: bool) -> Result<(), UiError> {
   let held = if on {
      Some(take(Tweak::CollapseChannels.name())?)
   } else {
      None
   };
   STATE.with_borrow_mut(|state| {
      state.collapsed = held;
      if let Some(button) = &state.button
         && let Err(err) = button.node.update(&face(on))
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
         let keys = add_shortcut(TOGGLE, &Shortcut {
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
   settings: Options,
   grants: [],
   description: "Folds the channel list away so only the server icons stay, with a button in the header or Ctrl+Shift+B",
   version: "0.2.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CollapseChannels {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      let was_collapsed = storage::get(SAVED).is_some_and(|saved| saved.trim() == "true");
      if options.remember
         && was_collapsed
         && let Err(err) = collapse(true)
      {
         warn("the channel list can't be hidden", err);
      }
      place_controls(&options);
      Ok(())
   }

   async fn ui_event(_tag: u32, event: Event, _place: Place) {
      if !matches!(event, Event::Press) {
         return;
      }
      let on = STATE.with_borrow(|state| state.collapsed.is_none());
      if let Err(err) = collapse(on) {
         warn("the channel list can't be hidden", err);
         toast("The channel list can't be hidden in this Discord version");
         return;
      }
      save(Options::load().remember);
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      if key == OptionsKey::Remember {
         save(options.remember);
      } else {
         place_controls(&options);
      }
   }
}
