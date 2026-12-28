use std::time::{
   SystemTime,
   UNIX_EPOCH,
};

use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const DISCORD_EPOCH: u128 = 1_420_070_400_000;
const DAY_MS: u128 = 86_400_000;

fn request(app: &App, days_old: u128, name: &str, shared: Value) {
   app.answers("GET /users/*/profile", shared);
   let now = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .expect("the clock is past 1970");
   let made = now.as_millis() - days_old * DAY_MS - DISCORD_EPOCH;
   let id = (made << 22).to_string();
   let user = json!({ "id": id, "username": name, "avatar": null });
   app.happens((
      "RELATIONSHIP_ADD",
      json!({ "id": id, "type": 3, "user": user }),
   ));
}

#[test]
fn warns_about_a_request_from_a_brand_new_stranger() {
   with_plugin(|app| {
      request(
         app,
         2,
         "freshacc",
         json!({ "mutual_guilds": [], "mutual_friends_count": 0 }),
      );

      let banners = app.banners();
      assert_eq!(banners.len(), 1, "{banners:?}");
      assert_eq!(
         banners[0].title,
         "Careful with the friend request from freshacc"
      );
      let facts =
         "Account 2 days old · no shared servers · no shared friends · no profile picture.";
      assert!(banners[0].body.starts_with(facts), "{banners:?}");
   });
}

#[test]
fn stays_quiet_for_an_old_account_with_shared_friends() {
   with_plugin(|app| {
      request(
         app,
         900,
         "oldpal",
         json!({ "mutual_guilds": [{ "id": "5" }], "mutual_friends_count": 3 }),
      );
      assert!(app.banners().is_empty());
   });
}
