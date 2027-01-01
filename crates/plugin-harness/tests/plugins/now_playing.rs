use phoenix_runtime::CommandEnd;
use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::json;

use crate::friend_list::{
   SOMEBODY_ELSE,
   online,
   playing,
   signs_in,
};

fn says(app: &App, text: &str) -> bool {
   assert_eq!(app.command("nowplaying", ""), CommandEnd::Nothing);
   app.page().texts().iter().any(|line| line.contains(text))
}

fn games(app: &App) -> Vec<String> {
   assert_eq!(app.command("nowplaying", ""), CommandEnd::Nothing);
   app.page().cards().into_iter().map(str::to_owned).collect()
}

#[test]
fn shows_friends_who_were_online_before_discord_started() {
   with_plugin(|app| {
      signs_in(app, app.me(), &[5, 6], &json!([]));
      online(app, &[5], &playing("Moon Garden"));
      assert_eq!(games(app), ["Moon Garden \u{b7} 1"]);
   });
}

#[test]
fn another_account_signing_in_changes_nothing() {
   with_plugin(|app| {
      signs_in(app, app.me(), &[5, 6], &json!([]));
      online(app, &[5], &playing("Moon Garden"));
      signs_in(app, SOMEBODY_ELSE, &[], &json!([]));
      online(app, &[9], &playing("Moon Garden"));
      assert_eq!(games(app), ["Moon Garden \u{b7} 1"]);
   });
}

#[test]
fn says_when_nobody_is_online() {
   with_plugin(|app| {
      assert!(says(app, "Still learning what your friends are doing."));
      signs_in(app, app.me(), &[5], &json!([]));
      online(app, &[], &json!([]));
      assert!(says(app, "None of your friends is online right now."));
   });
}
