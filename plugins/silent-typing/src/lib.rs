use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Trouble,
   Verdict,
   app,
   options::{
      self,
      Value,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen::{
      self,
      Shown,
      Slot,
   },
   store,
   view::{
      Button,
      ButtonLook,
      Node,
      Part,
      Touch,
   },
};

const SWITCH: &str = "enabled";
const TYPING: u32 = 1;
const BUTTON: u32 = 2;
const DONE: u16 = 204;
const FRAME: &str = r##"<path d="M4 5h16a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3H4a3 3 0 0 1-3-3V8a3 3 0 0 1 3-3Zm0 2a1 1 0 0 0-1 1v8a1 1 0 0 0 1 1h16a1 1 0 0 0 1-1V8a1 1 0 0 0-1-1Z"/>"##;
const ALL_KEYS: &str =
   r##"<path d="M5 9h2v2H5zM9 9h2v2H9zM13 9h2v2h-2zM17 9h2v2h-2zM8 13h8v2H8z"/>"##;
const CROSSED_KEYS: &str = r##"<path d="M5 9h2v2H5zM9 9h2v2H9zM17 9h2v2h-2zM13 13h3v2h-3zM20.3 2.3l1.4 1.4-18 18-1.4-1.4z"/>"##;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "enabled",
      title = "Silent typing",
      about = "Others don't see that you are typing",
      usual = true
   )]
   enabled:     bool,
   #[option(
      key = "show_button",
      title = "Chat bar button",
      about = "Puts a keyboard button next to the message box to switch Silent typing on and off",
      usual = true
   )]
   show_button: bool,
}

struct ChatBar {
   _mounted: Shown,
   node:     Node,
}

#[derive(Default)]
struct State {
   interceptor: Option<rest::Watch>,
   chat_bar:    Option<ChatBar>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn button(silent: bool) -> Part {
   let (label, keys) = if silent {
      ("Silent typing (on)", CROSSED_KEYS)
   } else {
      ("Silent typing (off)", ALL_KEYS)
   };
   let svg = format!(
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#ffffff" fill-rule="evenodd">{FRAME}{keys}</svg>"##
   );
   Part::Button(Button {
      label:    label.to_owned(),
      icon:     Some(Icon::Drawn(svg)),
      look:     ButtonLook::Symbol,
      active:   silent,
      disabled: false,
   })
}

fn place_button(silent: bool) -> Result<ChatBar, Trouble> {
   let node = Node::new(BUTTON, &button(silent))?;
   let mounted = screen::place(Slot::ComposerActions, &node)?;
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
         Some(chat_bar) => chat_bar.node.change(&button(options.enabled)),
         None => place_button(options.enabled).map(|chat_bar| state.chat_bar = Some(chat_bar)),
      };
      if let Err(err) = shown {
         app::warn(&format!(
            "silent-typing: the chat bar button is not shown: {}",
            err.name()
         ));
      }
   });
}

fn choice_in(saved: &str) -> Option<bool> {
   saved.trim().parse().ok()
}

fn move_old_choice() {
   let Some(saved) = store::read(SWITCH) else {
      return;
   };
   let moved =
      choice_in(&saved).is_none_or(|silent| options::change(SWITCH, &Value::Switch(silent)));
   if moved {
      store::forget(SWITCH);
   } else {
      app::warn("silent-typing: the saved choice could not be moved into the settings");
   }
}

struct SilentTyping;

#[velacord_sdk::plugin(
   options: Options,
   description: "Hides from others that you are typing, with a button in the chat bar to switch it",
   version: "1.3.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SilentTyping {
   async fn start() -> Result<(), String> {
      move_old_choice();
      let interceptor =
         rest::hold_requests(TYPING, &Route::to(Endpoint::Typing).only(Method::Post));
      STATE.with_borrow_mut(|state| state.interceptor = Some(interceptor));
      show(&Options::load());
      Ok(())
   }

   fn asked(_tag: u32, _request: Request, _body: &Tree) -> Verdict {
      if !Options::load().enabled {
         return Verdict::Keep;
      }
      rest::answer_instead(DONE, "");
      Verdict::Drop
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag != BUTTON || !matches!(event, Touch::Pressed) {
         return;
      }
      let silent = !Options::load().enabled;
      if !options::change(SWITCH, &Value::Switch(silent)) {
         app::warn("silent-typing: the switch could not be saved");
         screen::toast("Couldn't switch Silent typing");
      }
      show(&Options::load());
   }

   async fn changed(_key: OptionsKey, options: Options) {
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
