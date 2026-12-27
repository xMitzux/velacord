use phoenix_runtime::MountSlot;
use plugin_harness::{
   App,
   scenario,
};
use serde_json::{
   Value,
   json,
};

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
   app.button(MountSlot::AccountActions).press();
   let page = app.page();
   let at = page
      .buttons()
      .iter()
      .position(|shown| *shown == label)
      .expect("the menu has that button");
   page.press(at);
}

scenario!(hides_activities_and_shows_them_again, |app| {
   assert_eq!(app.button(MountSlot::AccountActions).label(), "Activities: shown");
   assert_eq!(app.presence(&activities()), activities());

   press_in_menu(&app, "Hide now");
   assert_eq!(app.button(MountSlot::AccountActions).label(), "Activities: hidden from others");
   assert_eq!(app.presence(&activities()), only_the_custom_status());

   press_in_menu(&app, "Show again");
   assert_eq!(app.button(MountSlot::AccountActions).label(), "Activities: shown");
   assert_eq!(app.presence(&activities()), activities());
});

scenario!(hides_only_what_was_picked, |app| {
   app.button(MountSlot::AccountActions).press();
   app.page().check("Music, like Spotify", false);
   app.page().check(CUSTOM_STATUS, true);
   press_in_menu(&app, "Hide now");

   assert_eq!(app.presence(&activities()), json!([{ "type": 2, "name": "Spotify" }]));
});

scenario!(stays_hidden_after_a_restart, |app| {
   press_in_menu(&app, "Hide now");
   app.restart();

   assert_eq!(app.button(MountSlot::AccountActions).label(), "Activities: hidden from others");
   assert_eq!(app.presence(&activities()), only_the_custom_status());
});
