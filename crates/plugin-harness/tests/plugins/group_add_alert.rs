use std::time::Duration;

use plugin_harness::{
   App,
   scenario,
};
use serde_json::json;

fn added(app: &App, members: &[serde_json::Value]) {
   app.dispatch("CHANNEL_CREATE", &json!({
      "id": "700",
      "type": 3,
      "name": "free stuff",
      "owner_id": "77",
      "recipients": members,
   }));
}

fn alerts(app: &App) -> Vec<(String, String)> {
   app.elapse(Duration::from_millis(3_500));
   app.banners()
      .into_iter()
      .map(|banner| (banner.title, banner.body))
      .collect()
}

scenario!(tells_who_added_you_and_how_many_strangers_are_in_it, |app| {
   added(app, &[
      json!({ "id": "77", "username": "lurer" }),
      json!({ "id": "78", "username": "helper" }),
   ]);
   app.dispatch("MESSAGE_CREATE", &json!({
      "id": "900",
      "channel_id": "700",
      "type": 1,
      "content": "",
      "author": { "id": "77", "username": "lurer" },
      "mentions": [{ "id": app.me().to_string(), "username": "me" }],
   }));

   let alerts = alerts(app);
   assert_eq!(alerts.len(), 1, "{alerts:?}");
   assert_eq!(alerts[0].0, "lurer added you to a group");
   assert!(alerts[0].1.starts_with("\"free stuff\" with lurer, helper."), "{alerts:?}");
   assert!(alerts[0].1.contains("2 people in it are not your friends"), "{alerts:?}");
});

scenario!(counts_a_friend_in_the_group_as_known, |app| {
   let friend = app.user();
   friend.befriend();
   added(app, &[
      json!({ "id": "77", "username": "lurer" }),
      json!({ "id": friend.id().to_string(), "username": "pal" }),
   ]);

   let alerts = alerts(app);
   assert_eq!(alerts.len(), 1, "{alerts:?}");
   assert_eq!(alerts[0].0, "You were added to a group");
   assert!(alerts[0].1.contains("1 person in it is not your friend"), "{alerts:?}");
});

scenario!(stays_quiet_for_a_group_you_started, |app| {
   app.dispatch("CHANNEL_CREATE", &json!({
      "id": "700",
      "type": 3,
      "owner_id": app.me().to_string(),
      "recipients": [{ "id": "77", "username": "lurer" }],
   }));

   assert!(alerts(app).is_empty());
});
