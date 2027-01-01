use phoenix_runtime::ButtonSpot;
use plugin_harness::{
   App,
   Bond,
   with_plugin,
};
use serde_json::json;

use crate::friend_list::{
   SOMEBODY_ELSE,
   online,
   signs_in,
   starts,
};

fn befriend(app: &App) -> u64 {
   let friend = app.world().add_person();
   app.world().person(friend).bond = Some(Bond::Friend);
   friend
}

fn number(app: &App) -> String {
   app.button(ButtonSpot::ServerList).label().to_owned()
}

#[test]
fn counts_online_friends() {
   with_plugin(|app| {
      let friends = [befriend(app), befriend(app), befriend(app)];
      signs_in(app, app.me(), &friends, &json!([]));
      online(app, &friends[..1], &json!([]));
      assert_eq!(number(app), "1 on");
      starts(app, friends[1], &json!([]));
      starts(app, 404, &json!([]));
      assert_eq!(number(app), "2 on");
      signs_in(app, SOMEBODY_ELSE, &[], &json!([]));
      online(app, &[404], &json!([]));
      assert_eq!(number(app), "2 on");
   });
}

#[test]
fn another_account_takes_no_friends_away() {
   with_plugin(|app| {
      let friends = [befriend(app), befriend(app)];
      app.button(ButtonSpot::ServerList).press();
      online(app, &friends, &json!([]));
      online(app, &[404], &json!([]));
      assert_eq!(number(app), "2 on");
   });
}

#[test]
fn counts_servers_when_set_to() {
   with_plugin(|app| {
      app.world().with_new_server();
      befriend(app);
      app.set("mode", "both");
      assert_eq!(number(app), "1 srv");
   });
}
