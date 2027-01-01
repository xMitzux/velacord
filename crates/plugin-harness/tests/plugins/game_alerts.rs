use plugin_harness::with_plugin;
use serde_json::json;

use crate::friend_list::{
   online,
   playing,
   signs_in,
   starts,
};

#[test]
fn tells_when_a_picked_friend_starts_a_game() {
   with_plugin(|app| {
      app.set("people", "5");
      signs_in(app, app.me(), &[5, 6], &json!([]));
      online(app, &[5, 6], &json!([]));
      starts(app, 6, &playing("Moon Garden"));
      assert!(app.banners().is_empty());
      starts(app, 5, &playing("Moon Garden"));
      let banners = app.banners();
      assert_eq!(banners.len(), 1);
      assert!(banners[0].title.ends_with("started playing Moon Garden"));
   });
}
