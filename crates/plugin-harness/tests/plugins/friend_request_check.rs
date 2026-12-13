use std::time::{
   Duration,
   SystemTime,
   UNIX_EPOCH,
};

use plugin_harness::{
   App,
   scenario,
};
use serde_json::json;

const DISCORD_EPOCH: u64 = 1_420_070_400_000;

fn made_ago(age: Duration) -> u64 {
   let now = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .expect("the clock is past 1970");
   let at = u64::try_from((now - age).as_millis()).expect("the time fits");
   (at - DISCORD_EPOCH) << 22
}

fn request(app: &App, id: u64, name: &str) {
   app.dispatch("RELATIONSHIP_ADD", &json!({
      "id": id.to_string(),
      "type": 3,
      "user": { "id": id.to_string(), "username": name, "avatar": null },
   }));
}

scenario!(warns_about_a_request_from_a_brand_new_stranger, |app| {
   app.answer("/users/", 200, &json!({ "mutual_guilds": [], "mutual_friends_count": 0 }));
   request(app, made_ago(Duration::from_secs(2 * 86_400)), "freshacc");

   let banners = app.banners();
   assert_eq!(banners.len(), 1);
   assert_eq!(banners[0].title, "Careful with the friend request from freshacc");
   assert!(
      banners[0]
         .body
         .starts_with("Account 2 days old · no shared servers · no shared friends · no profile picture."),
      "{}",
      banners[0].body
   );
});

scenario!(stays_quiet_for_an_old_account_with_shared_friends, |app| {
   app.answer("/users/", 200, &json!({ "mutual_guilds": [{ "id": "5" }], "mutual_friends_count": 3 }));
   request(app, made_ago(Duration::from_secs(900 * 86_400)), "oldpal");

   assert!(app.banners().is_empty());
});
