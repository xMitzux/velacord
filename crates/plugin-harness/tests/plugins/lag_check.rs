use std::time::{
   SystemTime,
   UNIX_EPOCH,
};

use phoenix_runtime::CommandOutcome;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const DISCORD: &str = "https://discord.com/api/v9/gateway";
const STATUS: &str = "https://discordstatus.com/api/v2/summary.json";
const DISCORD_EPOCH: u64 = 1_420_070_400_000;

fn sent_ago(ms: u64) -> Message {
   let now = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .expect("the clock is after 1970");
   let now = u64::try_from(now.as_millis()).expect("the time fits");
   Message::new((now - ms - DISCORD_EPOCH) << 22)
}

fn check(app: &App, discord_works: bool, incidents: Value) {
   if discord_works {
      app.answers(DISCORD, json!({ "url": "wss://gateway.discord.gg" }));
   } else {
      app.returns(DISCORD, 503);
   }
   app.answers(STATUS, json!({ "incidents": incidents }));
   assert_eq!(app.command("lag", ""), CommandOutcome::Nothing);
   app.page().press("Check now");
}

fn says(app: &App, text: &str) {
   let page = app.page();
   assert!(
      page.texts().iter().any(|shown| shown.contains(text)),
      "{:?}",
      page.texts()
   );
}

#[test]
fn says_that_everything_is_fine() {
   with_plugin(|app| {
      check(app, true, json!([]));
      says(app, "Nothing is slow right now.");
      assert_eq!(app.page().buttons(), ["Check again"]);
   });
}

#[test]
fn blames_discord_when_only_discord_fails() {
   with_plugin(|app| {
      check(app, false, json!([]));
      says(app, "but your internet works");
   });
}

#[test]
fn names_the_problem_discord_reports() {
   with_plugin(|app| {
      check(
         app,
         true,
         json!([{ "name": "Slow messages", "impact": "major" }]),
      );
      says(app, "Discord reports a problem: Slow messages");
   });
}

#[test]
fn notices_messages_that_arrive_late() {
   with_plugin(|app| {
      for wait in [50, 60, 70, 80, 30_000] {
         app.happens(&sent_ago(wait));
      }
      check(app, true, json!([]));
      says(app, "Some messages reached you late");
   });
}

#[test]
fn asks_nobody_before_the_button_is_pressed() {
   with_plugin(|app| {
      assert_eq!(app.command("lag", ""), CommandOutcome::Nothing);
      says(app, "Press the button");
      assert!(app.requests().is_empty());
   });
}
