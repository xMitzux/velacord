mod pin;
mod window;

use velacord_sdk::{
   Spot,
   Tree,
   Trouble,
   app,
   commands,
   commands::{
      Answer,
      Field,
      Slash,
   },
   desktop,
   lock::{
      self,
      Face,
      Lock,
      Mood,
   },
   looks::{
      self,
      LookTrouble,
   },
   options,
   options::{
      List,
      Value,
   },
   screen::{
      self,
      Fixed,
      Fixture,
      Shown,
      Slot,
   },
   store,
   view::{
      Button,
      ButtonLook,
      Part,
      Touch,
   },
};

use crate::{
   pin::Pin,
   window::Wish,
};

const SET_PIN: &str = "setPin";
const LOCK_NOW: &str = "lockNow";
const HOTKEY: &str = "hotkey";
const LOCK_BUTTON: &str = "lockButton";
const AT_START: &str = "lockOnStartup";
const AUTO_LOCK: &str = "autoLockMinutes";
const PICTURE: &str = "picture";

const USUAL_KEYS: &str = "Control+0";
const USUAL_MINUTES: &str = "5";
const SAVED: &str = "lock";
const PICKED: &str = "background-";
const OPEN: &str = "open";
const FREE_TRIES: u32 = 3;
const MOST_SECONDS: u32 = 60;
const LOOK_EVERY_MS: u32 = 5000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Part,
   Watch,
   CoolDown,
   Button,
   Keys,
   Command,
   Screen,
   PinWindow,
   Current,
   New,
   Repeat,
   Remove,
   Cancel,
   Save,
   PictureWindow,
   OwnPicture,
   UsualPicture,
}

#[derive(Default)]
struct State {
   pin:     Option<Pin>,
   locked:  bool,
   wrong:   u32,
   picture: Option<String>,
}

velacord_sdk::memory! {
   static BUTTON: Fixture = Fixture::new(Slot::AccountActions, Hook::Button as u32);
   KEYS: Option<Shown>;
   HELD: Option<Lock>;
   STATE: State;
   ACTIVE_AT: Cell<u64>;
}

impl State {
   fn load() -> Self {
      let Some(saved) = store::load::<Tree>(SAVED) else {
         return Self::default();
      };
      Self {
         pin:     saved.at("pin").as_ref().and_then(Pin::read),
         locked:  saved.truth("locked").unwrap_or(false),
         wrong:   saved
            .id("wrong")
            .and_then(|wrong| u32::try_from(wrong).ok())
            .unwrap_or(0),
         picture: saved.text("picture"),
      }
   }

   fn json(&self) -> String {
      let pin = self
         .pin
         .as_ref()
         .map_or_else(|| "null".to_owned(), Pin::json);
      let picture = self
         .picture
         .as_ref()
         .map_or_else(|| "null".to_owned(), |name| format!("\"{name}\""));
      format!(
         r#"{{"pin":{pin},"locked":{},"wrong":{},"picture":{picture}}}"#,
         self.locked, self.wrong
      )
   }
}

fn change(change: impl FnOnce(&mut State)) -> bool {
   let json = STATE.with_borrow_mut(|state| {
      change(state);
      state.json()
   });
   let saved = store::write(SAVED, &json);
   if let Err(why) = &saved {
      app::warn(&format!("discord-lock: saving: {}", why.name()));
   }
   remember();
   saved.is_ok()
}

fn has_pin() -> bool {
   STATE.with_borrow(|state| state.pin.is_some())
}

fn picture() -> Option<String> {
   STATE.with_borrow(|state| state.picture.clone())
}

fn is_locked() -> bool {
   HELD.with_borrow(Option::is_some)
}

fn face() -> Face {
   Face {
      title:   "Discord locked".to_owned(),
      line:    "Enter your PIN to unlock.".to_owned(),
      hint:    "Enter PIN".to_owned(),
      button:  "Unlock".to_owned(),
      note:    "Stays locked even if Discord is restarted.".to_owned(),
      picture: picture(),
   }
}

fn remember() {
   let locks = has_pin()
      && (STATE.with_borrow(|state| state.locked) || options::switched_on(AT_START, true));
   if let Err(why) = lock::from_start(locks.then(face).as_ref()) {
      app::warn(&format!("discord-lock: next start: {}", why.name()));
   }
}

fn hold() {
   match lock::lock_now(Hook::Screen, &face()) {
      Ok(held) => {
         HELD.set(Some(held));
         change(|state| state.locked = true);
         if wait_after(STATE.with_borrow(|state| state.wrong)) > 0 {
            app::later(Hook::CoolDown, 0);
         }
      },
      Err(why) => {
         app::warn(&format!("discord-lock: locking: {}", why.name()));
         screen::toast(match why {
            Trouble::OtherSystem => "Discord Lock only works on Windows",
            _ => "Discord couldn't be locked. Try again in a moment",
         });
      },
   }
}

fn lock_or_ask() {
   if is_locked() {
      return;
   }
   if has_pin() {
      hold();
   } else {
      window::ask_pin(false);
   }
}

fn unlock() {
   HELD.set(None);
   ACTIVE_AT.set(app::clock());
   change(|state| {
      state.locked = false;
      state.wrong = 0;
   });
}

fn answer(text: &str, mood: Mood) {
   HELD.with_borrow(|held| {
      if let Some(held) = held {
         held.answer(text, mood);
      }
   });
}

const fn wait_after(wrong: u32) -> u32 {
   let seconds = wrong.saturating_sub(FREE_TRIES).saturating_mul(5);
   if seconds < MOST_SECONDS {
      seconds
   } else {
      MOST_SECONDS
   }
}

async fn cool_down() {
   let seconds = wait_after(STATE.with_borrow(|state| state.wrong));
   for left in (1..=seconds).rev() {
      answer(&format!("Too many attempts. Wait {left}s."), Mood::Wait);
      app::sleep(1000).await;
   }
   answer("", Mood::Quiet);
}

async fn is_right(text: &str) -> bool {
   let Some(pin) = STATE.with_borrow(|state| state.pin.clone()) else {
      return false;
   };
   pin.is(text).await
}

async fn entered(text: &str) {
   if is_right(text).await {
      unlock();
      return;
   }
   change(|state| state.wrong = state.wrong.saturating_add(1));
   if wait_after(STATE.with_borrow(|state| state.wrong)) > 0 {
      cool_down().await;
   } else {
      answer("Wrong PIN", Mood::Wrong);
   }
}

async fn fulfil(wish: Wish) {
   let (current, new) = match &wish {
      Wish::Save { current, new } => (current, Some(new)),
      Wish::Remove { current } => (current, None),
   };
   if has_pin() && !is_right(current).await {
      window::refuse("The current PIN is wrong");
      return;
   }
   let pin = match new {
      Some(new) => {
         let Some(pin) = Pin::new(new).await else {
            window::refuse("The PIN couldn't be saved");
            return;
         };
         Some(pin)
      },
      None => None,
   };
   let removed = pin.is_none();
   let saved = change(|state| {
      state.pin = pin;
      state.wrong = 0;
   });
   if !saved {
      window::refuse("The PIN couldn't be saved");
      return;
   }
   window::close();
   show_settings();
   screen::toast(&if removed {
      "PIN removed. Discord can't be locked until you set a new one".to_owned()
   } else {
      saved_line()
   });
}

fn saved_line() -> String {
   let keys = options::text(HOTKEY, USUAL_KEYS);
   if KEYS.with_borrow(Option::is_some) {
      format!("PIN saved. Lock Discord with {}", keys.trim())
   } else {
      "PIN saved. Lock Discord with /lock".to_owned()
   }
}

fn show_settings() {
   let exists = has_pin();
   let mut list = List::default();
   list.button([
      SET_PIN,
      if exists { "Change PIN" } else { "Set PIN" },
      if exists {
         "A PIN is set. To change or remove it, you need the current one."
      } else {
         "No PIN yet. Until you set one, Discord can't be locked."
      },
   ]);
   list.button([
      LOCK_NOW,
      "Lock Discord now",
      "Typing /lock in any chat does the same.",
   ]);
   list.line(
      [
         HOTKEY,
         "Lock hotkey",
         "Works while Discord is in front. Format like Control+0 or Control+Shift+L; leave empty to turn it off.",
      ],
      USUAL_KEYS,
   );
   list.switch(
      [
         LOCK_BUTTON,
         "Lock button",
         "Shows a small lock in your panel at the bottom left. One click locks Discord.",
      ],
      true,
   );
   list.switch(
      [
         AT_START,
         "Lock on startup",
         "Discord starts locked every time. When off, it only starts locked if it was locked when it closed.",
      ],
      true,
   );
   list.one_of(
      [
         AUTO_LOCK,
         "Auto-lock",
         "Locks after this long without mouse or keyboard use in Discord.",
      ],
      USUAL_MINUTES,
      &[
         ["0", "Off"],
         ["1", "1 minute"],
         ["3", "3 minutes"],
         ["5", "5 minutes"],
         ["10", "10 minutes"],
         ["15", "15 minutes"],
         ["30", "30 minutes"],
      ],
   );
   list.button([
      PICTURE,
      "Lock screen picture",
      "The night sky of Velacord or a picture from your PC.",
   ]);
   list.show();
}

fn bind_keys(announce: bool) {
   screen::bind(
      &KEYS,
      &options::text(HOTKEY, USUAL_KEYS),
      screen::Keys::is_rarely_typed,
      |keys| screen::shortcut(Hook::Keys, keys),
   )
   .tell(
      "lock hotkey",
      &options::text(HOTKEY, USUAL_KEYS),
      "Use a format like Control+0",
      announce,
   );
}

fn show_button() {
   BUTTON.show(options::switched_on(LOCK_BUTTON, true), || {
      Part::from(Button::new("Lock Discord", ButtonLook::Symbol).named("Lock"))
   });
}

fn note_activity() {
   if desktop::in_front() == Some(true)
      && let Some(idle) = desktop::idle_ms()
   {
      let at = app::clock().saturating_sub(u64::from(idle));
      ACTIVE_AT.set(ACTIVE_AT.get().max(at));
   }
}

const fn is_due(minutes: u64, quiet_ms: u64) -> bool {
   minutes > 0 && quiet_ms >= minutes * 60_000
}

async fn watch() {
   loop {
      app::sleep(LOOK_EVERY_MS).await;
      note_activity();
      let minutes = options::text(AUTO_LOCK, USUAL_MINUTES).parse().unwrap_or(0);
      let quiet = app::clock().saturating_sub(ACTIVE_AT.get());
      if has_pin() && !is_locked() && is_due(minutes, quiet) {
         hold();
      }
   }
}

fn use_picture(picture: Option<String>) {
   change(|state| state.picture.clone_from(&picture));
   for file in store::files() {
      if file.starts_with(PICKED) && Some(&file) != picture.as_ref() {
         store::delete_file(&file);
      }
   }
   window::redraw_picture(picture.as_deref());
}

async fn choose_picture() {
   match looks::pick_picture().await {
      Ok(Some(file)) => use_picture(Some(file)),
      Ok(None) => {},
      Err(LookTrouble::Failed(why)) => {
         app::warn(&format!("discord-lock: picture: {why}"));
         screen::toast("This picture couldn't be used. Try a JPG, PNG or WebP");
      },
      Err(LookTrouble::OtherSystem) => {
         screen::toast("Pictures from your PC only work in the desktop app");
      },
   }
}

struct DiscordLock;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "windows",
   description: "Locks Discord behind your PIN, a word or a sentence. Starts locked, and locks with a hotkey, a button or after some minutes without you. Put your own picture on the lock screen",
   warning: "This is a screen lock against curious eyes, not encryption: it doesn't protect the files on your PC, Discord without Velacord opens as usual, and desktop notifications still show new messages. Saves a check value of your PIN on this PC, never the PIN itself",
   version: "1.0.0",
   min_velacord: "2026.12.31.1635",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DiscordLock {
   async fn start() -> Result<(), String> {
      let state = State::load();
      let locks = state.locked || lock::is_waiting();
      let has_pin = state.pin.is_some();
      STATE.set(state);
      ACTIVE_AT.set(app::clock());
      if locks {
         hold();
         if !has_pin {
            unlock();
         }
      } else {
         remember();
      }
      show_settings();
      show_button();
      bind_keys(false);
      Slash::new("lock", "Lock Discord behind your PIN")
         .icon("Lock")
         .asks([Field::text(OPEN, "Open something instead of locking")
            .one_of([("PIN", SET_PIN), ("Lock screen picture", PICTURE)])])
         .offer(Hook::Command);
      app::later(Hook::Watch, 0);
      Ok(())
   }

   async fn later(tag: Hook, _about: u64) {
      match tag {
         Hook::Watch => watch().await,
         Hook::CoolDown => cool_down().await,
         _ => {},
      }
   }

   async fn touched(tag: Hook, touch: Touch, _spot: Spot) {
      match (tag, touch) {
         (Hook::Button | Hook::Keys, Touch::Pressed) => lock_or_ask(),
         (Hook::Screen, Touch::Entered(text)) => entered(&text).await,
         (Hook::OwnPicture, Touch::Pressed) => choose_picture().await,
         (Hook::UsualPicture, Touch::Pressed) => use_picture(None),
         (tag, touch) => {
            if let Some(wish) = window::touched(tag, touch) {
               fulfil(wish).await;
            }
         },
      }
   }

   async fn pressed(key: String) {
      match key.as_str() {
         SET_PIN => window::ask_pin(has_pin()),
         LOCK_NOW => lock_or_ask(),
         PICTURE => window::show_picture(picture().as_deref()),
         _ => {},
      }
   }

   async fn changed(key: String, _now: Value) {
      match key.as_str() {
         HOTKEY => bind_keys(true),
         LOCK_BUTTON => show_button(),
         AT_START => remember(),
         AUTO_LOCK => ACTIVE_AT.set(app::clock()),
         _ => {},
      }
   }

   async fn run(_tag: Hook, call: commands::Call) -> Answer {
      match call.typed(OPEN) {
         SET_PIN => window::ask_pin(has_pin()),
         PICTURE => window::show_picture(picture().as_deref()),
         _ => lock_or_ask(),
      }
      Answer::Nothing
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn three_wrong_pins_are_free_and_then_the_wait_grows() {
      let waits = [0, 1, 3, 4, 5, 14, 15, 16, u32::MAX].map(wait_after);
      assert_eq!(waits, [0, 0, 0, 5, 10, 55, 60, 60, 60]);
   }

   #[test]
   fn it_only_locks_after_the_whole_time() {
      assert!(!is_due(0, u64::MAX));
      assert!(!is_due(5, 299_999));
      assert!(is_due(5, 300_000));
      assert!(is_due(30, 1_800_000));
   }
}
