use std::time::Duration;

use phoenix_runtime::{
   ButtonSpot,
   CommandEnd,
   LockMood,
};
use plugin_harness::{
   App,
   with_plugin,
};

const PIN: &str = "open sesame";

fn set_pin(app: &App, current: Option<&str>, new: &str) {
   app.press_option("setPin");
   if let Some(current) = current {
      app.page().write_in("Current PIN", current);
   }
   let hint = if current.is_some() { "New PIN" } else { "PIN" };
   app.page().write_in(hint, new);
   app.page().write_in("Repeat PIN", new);
   app.page().press("Save");
}

fn has_pin(app: &App) {
   set_pin(app, None, PIN);
   app.soon("the saved PIN", || !app.has_page());
   assert!(
      app.toasts()
         .iter()
         .any(|toast| toast.starts_with("PIN saved"))
   );
}

fn says(app: &App, wanted: &str) {
   app.soon(wanted, || {
      app.has_page() && app.page().texts().contains(&wanted)
   });
}

#[test]
fn without_a_pin_the_button_asks_for_one() {
   with_plugin(|app| {
      app.button(ButtonSpot::AccountActions).press();
      assert!(app.lock().is_none());
      assert_eq!(app.page().title(), "Set your PIN");
      app.page().press("Cancel");
      assert!(!app.has_page());
   });
}

#[test]
fn only_the_right_pin_opens_it() {
   with_plugin(|app| {
      has_pin(app);
      app.button(ButtonSpot::AccountActions).press();
      let lock = app.lock().expect("Discord is locked");
      assert_eq!(lock.face.title, "Discord locked");
      assert_eq!(lock.face.picture, None);
      for wrong in ["open sesam", "Open sesame", "1234"] {
         app.types_into_the_lock(wrong);
         let lock = app.lock().expect("Discord stays locked");
         assert_eq!(
            (lock.text.as_str(), lock.mood),
            ("Wrong PIN", LockMood::Wrong)
         );
      }
      app.types_into_the_lock("12345");
      let lock = app.lock().expect("Discord stays locked");
      assert_eq!(lock.mood, LockMood::Wait);
      assert_eq!(lock.text, "Too many attempts. Wait 5s.");
      app.soon("the end of the wait", || {
         app.lock().is_some_and(|lock| lock.mood == LockMood::Quiet)
      });
      app.types_into_the_lock(PIN);
      assert!(app.lock().is_none());
   });
}

#[test]
fn it_stays_locked_when_the_plugin_starts_again() {
   with_plugin(|app| {
      has_pin(app);
      app.restart();
      assert!(app.lock().is_none());
      app.button(ButtonSpot::AccountActions).press();
      app.restart();
      app.wait(Duration::from_secs(4));
      assert!(app.lock().is_some());
      app.types_into_the_lock(PIN);
      assert!(app.lock().is_none());
      app.restart();
      assert!(app.lock().is_none());
   });
}

#[test]
fn a_pin_is_only_changed_or_removed_with_the_current_one() {
   with_plugin(|app| {
      set_pin(app, None, "123");
      says(app, "The PIN needs 4 characters or more");
      app.page().press("Cancel");
      has_pin(app);
      set_pin(app, Some("wrong"), "new pin");
      says(app, "The current PIN is wrong");
      set_pin(app, Some(PIN), "new pin");
      app.soon("the changed PIN", || !app.has_page());
      app.button(ButtonSpot::AccountActions).press();
      app.types_into_the_lock(PIN);
      assert!(app.lock().is_some());
      app.types_into_the_lock("new pin");
      assert!(app.lock().is_none());
      app.press_option("setPin");
      app.page().write_in("Current PIN", "new pin");
      app.page().press("Remove PIN");
      app.soon("the removed PIN", || !app.has_page());
      app.button(ButtonSpot::AccountActions).press();
      assert!(app.lock().is_none());
      assert_eq!(app.page().title(), "Set your PIN");
   });
}

#[test]
fn without_lock_on_startup_it_still_remembers_that_it_was_locked() {
   let long_enough_to_open = Duration::from_secs(4);
   with_plugin(|app| {
      has_pin(app);
      app.set("lockOnStartup", false);
      app.restart_after(long_enough_to_open);
      assert!(app.lock().is_none());
      app.button(ButtonSpot::AccountActions).press();
      app.restart_after(long_enough_to_open);
      assert!(app.lock().is_some());
      app.types_into_the_lock(PIN);
      app.restart_after(long_enough_to_open);
      assert!(app.lock().is_none());
   });
}

#[test]
fn a_command_locks_too() {
   with_plugin(|app| {
      has_pin(app);
      assert_eq!(app.command("lock", ""), CommandEnd::Nothing);
      assert!(app.lock().is_some());
   });
}
