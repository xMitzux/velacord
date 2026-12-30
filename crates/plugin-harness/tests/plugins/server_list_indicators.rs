use phoenix_runtime::ButtonSpot;
use plugin_harness::{
   App,
   Bond,
   with_plugin,
};

fn befriend(app: &App) {
   let friend = app.world().add_person();
   app.world().person(friend).bond = Some(Bond::Friend);
}

#[test]
fn counts_online_friends() {
   with_plugin(|app| {
      befriend(app);
      befriend(app);
      app.button(ButtonSpot::ServerList).press();
      assert_eq!(app.button(ButtonSpot::ServerList).label(), "2 on");
   });
}

#[test]
fn counts_servers_when_set_to() {
   with_plugin(|app| {
      app.world().with_new_server();
      befriend(app);
      app.set("mode", "both");
      assert_eq!(app.button(ButtonSpot::ServerList).label(), "1 srv");
   });
}
