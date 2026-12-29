use std::time::Duration;

use phoenix_runtime::ButtonSpot;
use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::json;

const SERVERS: &str = "GET /users/@me/guilds";
const BULK: &str = "POST /read-states/ack-bulk";

fn press(app: &App) -> Vec<String> {
   app.button(ButtonSpot::ServerList).press();
   app.wait(Duration::from_secs(12));
   app.toasts()
}

fn bulk_acks(app: &App) -> Vec<String> {
   app.requests()
      .into_iter()
      .filter(|request| request.starts_with(BULK))
      .collect()
}

#[test]
fn marks_only_servers_with_unread_channels() {
   with_plugin(|app| {
      app.answers(SERVERS, json!([{ "id": "10" }, { "id": "20" }]));
      app.answers(
         "GET /guilds/10/channels",
         json!([{ "id": "11", "last_message_id": "500" }]),
      );
      app.answers(
         "GET /guilds/20/channels",
         json!([{ "id": "21", "last_message_id": null }]),
      );
      app.answers("POST /channels/*/messages/*/ack", json!({}));
      app.answers(BULK, json!({}));

      assert_eq!(press(app), [
         "Marking your servers as read",
         "Marked 1 server as read"
      ]);
      let acks = bulk_acks(app);
      assert_eq!(acks.len(), 1, "{acks:?}");
      assert!(
         acks[0].contains(r#""channel_id":"11""#) && !acks[0].contains(r#""21""#),
         "{acks:?}"
      );
   });
}

#[test]
fn says_when_everything_is_already_read() {
   with_plugin(|app| {
      app.answers(SERVERS, json!([]));
      assert_eq!(press(app), [
         "Marking your servers as read",
         "Everything is already read"
      ]);
      assert!(bulk_acks(app).is_empty());
   });
}

#[test]
fn says_when_discord_cannot_be_reached() {
   with_plugin(|app| {
      app.returns(SERVERS, 401);
      let failed = "Couldn't mark your servers as read. Check your connection and try again.";
      assert_eq!(press(app), ["Marking your servers as read", failed]);
   });
}
