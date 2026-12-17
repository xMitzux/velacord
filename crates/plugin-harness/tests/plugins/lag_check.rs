use std::time::{
   SystemTime,
   UNIX_EPOCH,
};

use plugin_harness::{
   App,
   Event,
   Message,
   scenario,
};
use serde_json::{
   Value,
   json,
};

const DISCORD: &str = "https://discord.com/api/v9/gateway";
const STATUS: &str = "https://discordstatus.com/api/v2/summary.json";
const DISCORD_EPOCH: u64 = 1_420_070_400_000;

fn sent_ago(ms: u64) -> u64 {
   let now = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .expect("the clock is after 1970")
      .as_millis();
   let now = u64::try_from(now).expect("the time fits");
   (now - ms - DISCORD_EPOCH) << 22
}

fn check(app: &App, discord: u16, incidents: &Value) {
   app.web(DISCORD, discord, &json!({ "url": "wss://gateway.discord.gg" }));
   app.web(STATUS, 200, &json!({ "incidents": incidents }));
   let _ = app.command("lag", "");
   app.page().press(0);
}

fn says(app: &App, text: &str) -> bool {
   app.page().texts().iter().any(|shown| shown.contains(text))
}

scenario!(says_that_everything_is_fine, |app| {
   check(app, 200, &json!([]));
   assert!(says(app, "Nothing is slow right now."));
   assert_eq!(app.page().buttons(), ["Check again"]);
});

scenario!(blames_discord_when_only_discord_fails, |app| {
   check(app, 503, &json!([]));
   assert!(says(app, "but your internet works"));
});

scenario!(names_the_problem_discord_reports, |app| {
   check(app, 200, &json!([{ "name": "Slow messages", "impact": "major" }]));
   assert!(says(app, "Discord reports a problem: Slow messages"));
});

scenario!(notices_messages_that_arrive_late, |app| {
   for wait in [50, 60, 70, 80, 30_000] {
      app.gateway(Event::MessageCreate, &Message::new(sent_ago(wait)));
   }
   check(app, 200, &json!([]));
   assert!(says(app, "Some messages reached you late"));
});

scenario!(asks_nobody_before_the_button_is_pressed, |app| {
   let _ = app.command("lag", "");
   assert!(says(app, "Press the button"));
   assert_eq!(app.requests(), []);
});
