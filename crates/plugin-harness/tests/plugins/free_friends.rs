use phoenix_runtime::CommandEnd;
use plugin_harness::with_plugin;
use serde_json::json;

use crate::friend_list::{
   SOMEBODY_ELSE,
   online,
   playing,
   signs_in,
};

#[test]
fn lists_who_is_busy_after_every_sign_in() {
   with_plugin(|app| {
      signs_in(app, app.me(), &[5, 6], &json!([]));
      online(app, &[5], &playing("Moon Garden"));
      signs_in(app, SOMEBODY_ELSE, &[], &json!([]));
      assert_eq!(app.command("free", ""), CommandEnd::Nothing);
      let page = app.page();
      let busy = page
         .texts()
         .iter()
         .any(|text| text.ends_with("playing Moon Garden"));
      assert!(busy, "{:?}", page.texts());
   });
}
