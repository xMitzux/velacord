use std::time::Duration;

use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const LIKELY_SPAM: u64 = 1 << 20;

fn warnings_after(app: &App, change: Value) -> Vec<String> {
   let me = json!({
      "id": app.me().to_string(),
      "username": "me",
      "email": "me@example.com",
      "phone": null,
      "mfa_enabled": true,
      "flags": 0,
   });
   app.happens(("READY", json!({ "session_id": "session", "user": me })));
   app.happens(("USER_UPDATE", change));
   app.wait(Duration::from_millis(3_500));
   app.banners()
      .into_iter()
      .map(|banner| banner.title)
      .collect()
}

#[test]
fn warns_when_two_factor_login_is_turned_off_elsewhere() {
   with_plugin(|app| {
      let change = json!({ "id": app.me().to_string(), "username": "me", "mfa_enabled": false });
      assert_eq!(warnings_after(app, change), [
         "Two-factor authentication was turned off"
      ]);
   });
}

#[test]
fn warns_when_the_email_or_username_changes() {
   with_plugin(|app| {
      let warnings = warnings_after(
         app,
         json!({
            "id": app.me().to_string(),
            "username": "someone-else",
            "email": "thief@example.com",
            "mfa_enabled": true,
         }),
      );
      assert_eq!(warnings, [
         "Your account email was changed",
         "Your username was changed"
      ]);
   });
}

#[test]
fn warns_when_discord_flags_the_account_as_spam() {
   with_plugin(|app| {
      let change = json!({ "id": app.me().to_string(), "flags": LIKELY_SPAM });
      assert_eq!(warnings_after(app, change), [
         "Discord marked your account as likely spam"
      ]);
   });
}

#[test]
fn ignores_someone_elses_profile_update() {
   with_plugin(|app| {
      let them = (app.me() + 1).to_string();
      let change = json!({ "id": them, "username": "other", "mfa_enabled": false });
      assert!(warnings_after(app, change).is_empty());
   });
}
