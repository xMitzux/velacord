use std::cell::RefCell;

use exports::velacord::plugin::{
   discord_write_handler::RequestVerdict,
   ui_handler::Event,
};
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::{
      intercept_requests,
      respond_locally,
   },
   entities::Body,
   log::{
      Level,
      write,
   },
   settings::{
      Value,
      set,
   },
   storage,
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
      UiError,
      mount,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Slot,
};

const SWITCH: &str = "enabled";
const TYPING: u32 = 1;
const BUTTON: u32 = 2;
const DONE: u16 = 204;
const FRAME: &str = r##"<path d="M4 5h16a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3H4a3 3 0 0 1-3-3V8a3 3 0 0 1 3-3Zm0 2a1 1 0 0 0-1 1v8a1 1 0 0 0 1 1h16a1 1 0 0 0 1-1V8a1 1 0 0 0-1-1Z"/>"##;
const ALL_KEYS: &str = r##"<path d="M5 9h2v2H5zM9 9h2v2H9zM13 9h2v2h-2zM17 9h2v2h-2zM8 13h8v2H8z"/>"##;
const CROSSED_KEYS: &str = r##"<path d="M5 9h2v2H5zM9 9h2v2H9zM17 9h2v2h-2zM13 13h3v2h-3zM20.3 2.3l1.4 1.4-18 18-1.4-1.4z"/>"##;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "enabled",
      title = "Silent typing",
      description = "Others don't see that you are typing",
      default = true
   )]
   enabled:     bool,
   #[setting(
      key = "show_button",
      title = "Chat bar button",
      description = "Puts a keyboard button next to the message box to switch Silent typing on and off",
      default = true
   )]
   show_button: bool,
}

struct ChatBar {
   _mounted: Mounted,
   node:     Node,
}

#[derive(Default)]
struct State {
   interceptor: Option<Interceptor>,
   chat_bar:    Option<ChatBar>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn button(silent: bool) -> Component {
   let (label, keys) = if silent {
      ("Silent typing (on)", CROSSED_KEYS)
   } else {
      ("Silent typing (off)", ALL_KEYS)
   };
   let svg = format!(
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#ffffff" fill-rule="evenodd">{FRAME}{keys}</svg>"##
   );
   Component::Button(Button {
      label:    label.to_owned(),
      icon:     Some(Icon::Svg(svg)),
      style:    ButtonStyle::Icon,
      active:   silent,
      disabled: false,
   })
}

fn place_button(silent: bool) -> Result<ChatBar, UiError> {
   let node = Node::create(BUTTON, &button(silent))?;
   let mounted = mount(Slot::ComposerActions.name(), &node)?;
   Ok(ChatBar {
      _mounted: mounted,
      node,
   })
}

fn show(options: &Options) {
   STATE.with_borrow_mut(|state| {
      if !options.show_button {
         state.chat_bar = None;
         return;
      }
      let shown = match &state.chat_bar {
         Some(chat_bar) => chat_bar.node.update(&button(options.enabled)),
         None => place_button(options.enabled).map(|chat_bar| state.chat_bar = Some(chat_bar)),
      };
      if let Err(err) = shown {
         write(Level::Warn, &format!("silent-typing: the chat bar button is not shown: {}", err.name()));
      }
   });
}

fn choice_in(saved: &str) -> Option<bool> {
   saved.trim().parse().ok()
}

fn move_old_choice() {
   let Some(saved) = storage::get(SWITCH) else {
      return;
   };
   let moved = choice_in(&saved).is_none_or(|silent| set(SWITCH, &Value::Switch(silent)));
   if moved {
      storage::delete(SWITCH);
   } else {
      write(Level::Warn, "silent-typing: the saved choice could not be moved into the settings");
   }
}

struct SilentTyping;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write],
   description: "Hides from others that you are typing, with a button in the chat bar to switch it",
   version: "1.3.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SilentTyping {
   async fn init() -> Result<(), String> {
      move_old_choice();
      let interceptor = intercept_requests(TYPING, &Route {
         method:   Some(Method::Post),
         endpoint: Api::Typing.into(),
      });
      STATE.with_borrow_mut(|state| state.interceptor = Some(interceptor));
      show(&Options::load());
      Ok(())
   }

   fn discord_request(_tag: u32, _request: Request, _body: &Body) -> RequestVerdict {
      if !Options::load().enabled {
         return RequestVerdict::Keep;
      }
      respond_locally(DONE, "");
      RequestVerdict::Drop
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if tag != BUTTON || !matches!(event, Event::Press) {
         return;
      }
      let silent = !Options::load().enabled;
      if !set(SWITCH, &Value::Switch(silent)) {
         write(Level::Warn, "silent-typing: the switch could not be saved");
         toast("Couldn't switch Silent typing");
      }
      show(&Options::load());
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      show(&options);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn both_saved_choices_survive() {
      assert_eq!(choice_in("true"), Some(true));
      assert_eq!(choice_in("false"), Some(false));
   }

   #[test]
   fn an_unreadable_choice_leaves_the_setting_alone() {
      assert_eq!(choice_in("\"on\""), None);
   }
}
