use std::time::Duration;

use phoenix_runtime::MountSlot;
use plugin_harness::{
   Api,
   App,
   Method,
   scenario,
};
use serde_json::json;

fn press(app: &App) -> Vec<String> {
   app.button(MountSlot::ServerList).press();
   app.elapse(Duration::from_secs(12));
   app.toasts()
}

fn bulk_acks(app: &App) -> usize {
   app.requests()
      .iter()
      .filter(|request| {
         **request
            == Api::Other {
               method: Method::Post,
               path:   "/read-states/ack-bulk".to_owned(),
            }
      })
      .count()
}

scenario!(marks_only_servers_with_unread_channels, |app| {
   app.answer("/users/@me/guilds", 200, &json!([{ "id": "10" }, { "id": "20" }]));
   app.answer("/guilds/10/channels", 200, &json!([{ "id": "11", "last_message_id": "500" }]));
   app.answer("/guilds/20/channels", 200, &json!([{ "id": "21", "last_message_id": null }]));
   app.answer("/channels/", 200, &json!({}));
   app.answer("/read-states/ack-bulk", 200, &json!({}));

   assert_eq!(press(app), ["Marking your servers as read", "Marked 1 server as read"]);
   assert_eq!(bulk_acks(app), 1);
});

scenario!(says_when_everything_is_already_read, |app| {
   app.answer("/users/@me/guilds", 200, &json!([]));

   assert_eq!(press(app), ["Marking your servers as read", "Everything is already read"]);
   assert_eq!(bulk_acks(app), 0);
});

scenario!(says_when_discord_cannot_be_reached, |app| {
   app.answer("/users/@me/guilds", 401, &json!({}));

   assert_eq!(press(app), [
      "Marking your servers as read",
      "Couldn't mark your servers as read. Check your connection and try again."
   ]);
});
