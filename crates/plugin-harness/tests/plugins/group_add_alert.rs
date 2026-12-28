use std::time::Duration;

use plugin_harness::{
   App,
   Bond,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const LURER: &str = "77";

fn person(id: &str, name: &str) -> Value {
   json!({ "id": id, "username": name })
}

fn group(app: &App, owner: &str, members: &[Value]) {
   app.happens((
      "CHANNEL_CREATE",
      json!({
         "id": "700",
         "type": 3,
         "name": "free stuff",
         "owner_id": owner,
         "recipients": members,
      }),
   ));
}

fn alerts(app: &App) -> Vec<(String, String)> {
   app.wait(Duration::from_millis(3_500));
   app.banners()
      .into_iter()
      .map(|banner| (banner.title, banner.body))
      .collect()
}

#[test]
fn tells_who_added_you_and_how_many_strangers_are_in_it() {
   with_plugin(|app| {
      group(app, LURER, &[
         person(LURER, "lurer"),
         person("78", "helper"),
      ]);
      app.happens((
         "MESSAGE_CREATE",
         json!({
            "id": "900",
            "channel_id": "700",
            "type": 1,
            "content": "",
            "author": person(LURER, "lurer"),
            "mentions": [person(&app.me().to_string(), "me")],
         }),
      ));

      let alerts = alerts(app);
      let [(title, body)] = &alerts[..] else {
         panic!("one alert was expected: {alerts:?}");
      };
      assert_eq!(title, "lurer added you to a group");
      assert!(
         body.starts_with("\"free stuff\" with lurer, helper."),
         "{body}"
      );
      assert!(
         body.contains("2 people in it are not your friends"),
         "{body}"
      );
   });
}

#[test]
fn counts_a_friend_in_the_group_as_known() {
   with_plugin(|app| {
      let friend = app.world().add_person();
      app.world().person(friend).bond = Some(Bond::Friend);
      group(app, LURER, &[
         person(LURER, "lurer"),
         person(&friend.to_string(), "pal"),
      ]);

      let alerts = alerts(app);
      let [(title, body)] = &alerts[..] else {
         panic!("one alert was expected: {alerts:?}");
      };
      assert_eq!(title, "You were added to a group");
      assert!(body.contains("1 person in it is not your friend"), "{body}");
   });
}

#[test]
fn stays_quiet_for_a_group_you_started() {
   with_plugin(|app| {
      group(app, &app.me().to_string(), &[person(LURER, "lurer")]);
      assert!(alerts(app).is_empty());
   });
}
