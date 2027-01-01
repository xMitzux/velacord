use plugin_harness::with_plugin;
use serde_json::json;

use crate::friend_list::{
   online,
   playing,
   signs_in,
   starts,
};

#[test]
fn tells_when_enough_friends_play_the_same_game() {
   with_plugin(|app| {
      app.set("threshold", "2");
      signs_in(app, app.me(), &[5, 6], &json!([]));
      online(app, &[5, 6], &json!([]));
      starts(app, 5, &playing("Moon Garden"));
      assert!(app.banners().is_empty());
      starts(app, 6, &playing("Moon Garden"));
      let banners = app.banners();
      assert_eq!(banners.len(), 1);
      assert_eq!(banners[0].title, "2 friends are playing Moon Garden");
   });
}
