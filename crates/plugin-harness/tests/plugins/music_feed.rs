use phoenix_runtime::CommandEnd;
use plugin_harness::with_plugin;
use serde_json::json;

use crate::friend_list::{
   listening,
   online,
   signs_in,
   starts,
};

#[test]
fn keeps_what_friends_listen_to() {
   with_plugin(|app| {
      signs_in(app, app.me(), &[5], &json!([]));
      online(app, &[5], &json!([]));
      starts(app, 5, &listening("Blue Hour", "Night Choir"));
      starts(app, 9, &listening("Other Song", "Somebody"));
      assert_eq!(app.command("musicfeed", ""), CommandEnd::Nothing);
      let page = app.page();
      let texts = page.texts().join("\n");
      assert!(texts.contains("Blue Hour by Night Choir"), "{texts}");
      assert!(!texts.contains("Other Song"), "{texts}");
   });
}
