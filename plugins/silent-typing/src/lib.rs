use velacord_sdk::{
   Spot,
   Tree,
   Verdict,
   app,
   options,
   options::Value,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   screen::{
      Fixed,
      Fixture,
      Slot,
   },
   stay,
   store,
   view::{
      Button,
      ButtonLook,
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

velacord_sdk::options! {
   enabled = switch(on),
      "Silent typing",
      "Others don't see that you are typing";

   show_button as "show_button" = switch(on),
      "Button at the message box",
      "Puts a keyboard button next to the message box to switch Silent typing on and off";
}

velacord_sdk::memory! {
   static CHAT_BAR: Fixture = Fixture::new(Slot::ComposerActions, BUTTON);
}

fn button(silent: bool) -> Part {
   let (label, keys) = if silent {
      ("Others don't see you type", CROSSED_KEYS)
   } else {
      ("Others see you type", ALL_KEYS)
   };
   let svg = format!(
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#ffffff" fill-rule="evenodd">{FRAME}{keys}</svg>"##
   );
   Part::from(
      Button::new(label, ButtonLook::Symbol)
         .drawn(svg)
         .lit(silent),
   )
}

fn show(options: &Options) {
   CHAT_BAR.show(options.show_button, || button(options.enabled));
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
      stay(rest::hold_requests(
         TYPING,
         &Route::to(Endpoint::Typing).only(Method::Post),
      ));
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
