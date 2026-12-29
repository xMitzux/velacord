use phoenix_runtime::ButtonSpot;
use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const SHOWN: &str = "Activities: shown";
const HIDDEN: &str = "Activities: hidden from others";
const CUSTOM_STATUS: &str = "Custom status (Discord may clear it, set it again after)";

fn activities() -> Value {
   json!([
      { "type": 0, "name": "Some Game" },
      { "type": 2, "name": "Spotify" },
      { "type": 4, "name": "Custom Status" },
      { "type": 6, "name": "Hang Status" },
   ])
}

fn only_the_custom_status() -> Value {
   json!([{ "type": 4, "name": "Custom Status" }])
}

fn press_in_menu(app: &App, label: &str) {
   app.button(ButtonSpot::AccountActions).press();
   app.page().press(label);
}

fn others_see(app: &App, label: &str, seen: &Value) {
   assert_eq!(app.button(ButtonSpot::AccountActions).label(), label);
   assert_eq!(&app.presence(&activities()), seen);
}

#[test]
fn hides_activities_and_shows_them_again() {
   with_plugin(|app| {
      others_see(app, SHOWN, &activities());

      press_in_menu(app, "Hide now");
      others_see(app, HIDDEN, &only_the_custom_status());

      press_in_menu(app, "Show again");
      others_see(app, SHOWN, &activities());
   });
}

#[test]
fn hides_only_what_was_picked() {
   with_plugin(|app| {
      app.button(ButtonSpot::AccountActions).press();
      app.page().check("Music, like Spotify", false);
      app.page().check(CUSTOM_STATUS, true);
      press_in_menu(app, "Hide now");
      others_see(app, HIDDEN, &json!([{ "type": 2, "name": "Spotify" }]));
   });
}

#[test]
fn stays_hidden_after_a_restart() {
   with_plugin(|app| {
      press_in_menu(app, "Hide now");
      app.restart();
      others_see(app, HIDDEN, &only_the_custom_status());
   });
}
