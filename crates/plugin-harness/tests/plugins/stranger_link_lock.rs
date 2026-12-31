use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

const LINK: &str = "look https://example.com/page";
const FIRST: u64 = 100_000_000_000_000_011;
const SECOND: u64 = 100_000_000_000_000_012;

fn letter(id: u64, writer: u64) -> Message {
   Message::new(id).author(writer).text(LINK)
}

fn is_locked(app: &App, id: u64, writer: u64) -> bool {
   let shown = app.send_in(&letter(id, writer));
   let shown = shown.expect("Discord lets the message in");
   shown.at("/content") != LINK
}

fn unlock(app: &App, id: u64, writer: u64) {
   assert!(is_locked(app, id, writer));
   app.row(WhereInMenu::Message).press(&letter(id, writer));
   let shown = app.late_update().expect("the message changes");
   assert_eq!(shown.at("/id"), id.to_string().as_str());
   assert_eq!(shown.at("/content"), LINK);
}

#[test]
fn unlocking_puts_the_link_back() {
   with_plugin(|app| {
      unlock(app, 900, FIRST);
      assert_eq!(app.toasts().len(), 1);
   });
}

#[test]
fn trusted_people_stay_trusted_after_a_restart() {
   with_plugin(|app| {
      unlock(app, 900, FIRST);
      assert!(!is_locked(app, 901, FIRST));

      app.restart();
      assert!(!is_locked(app, 902, FIRST));
      assert!(is_locked(app, 903, SECOND));
   });
}

#[test]
fn trusting_one_more_after_a_restart_keeps_the_others() {
   with_plugin(|app| {
      unlock(app, 900, FIRST);
      app.restart();
      unlock(app, 901, SECOND);

      app.restart();
      assert!(!is_locked(app, 902, FIRST));
      assert!(!is_locked(app, 903, SECOND));
   });
}
