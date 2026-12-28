use phoenix_runtime::Gesture;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

fn tap(app: &App, author: u64) -> Option<Gesture> {
   app.double_tap(&Message::new(900).author(author))
}

#[test]
fn replies_to_others_and_edits_my_own() {
   with_plugin(|app| {
      assert_eq!(tap(app, app.me() + 1), Some(Gesture::Reply));
      assert_eq!(tap(app, app.me()), Some(Gesture::Edit));
   });
}

#[test]
fn replies_to_my_own_when_editing_is_off() {
   with_plugin(|app| {
      app.set("editOwn", false);
      assert_eq!(tap(app, app.me()), Some(Gesture::Reply));
   });
}

#[test]
fn leaves_the_tap_to_discord_with_both_off() {
   with_plugin(|app| {
      app.set("reply", false);
      app.set("editOwn", false);
      assert_eq!(tap(app, app.me() + 1), None);
   });
}
