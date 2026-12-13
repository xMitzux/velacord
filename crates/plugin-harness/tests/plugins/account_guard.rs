use std::time::Duration;

use plugin_harness::{
   App,
   scenario,
};
use serde_json::json;

fn signed_in(app: &App) {
   app.dispatch("READY", &json!({
      "session_id": "session",
      "user": {
         "id": app.me().to_string(),
         "username": "me",
         "email": "me@example.com",
         "phone": null,
         "mfa_enabled": true,
         "flags": 0,
      },
   }));
}

fn titles(app: &App) -> Vec<String> {
   app.elapse(Duration::from_millis(3_500));
   app.banners().into_iter().map(|banner| banner.title).collect()
}

scenario!(warns_when_two_factor_login_is_turned_off_elsewhere, |app| {
   signed_in(app);
   app.dispatch("USER_UPDATE", &json!({
      "id": app.me().to_string(),
      "username": "me",
      "mfa_enabled": false,
   }));

   assert_eq!(titles(app), ["Two-factor authentication was turned off"]);
});

scenario!(warns_when_the_email_or_username_changes, |app| {
   signed_in(app);
   app.dispatch("USER_UPDATE", &json!({
      "id": app.me().to_string(),
      "username": "someone-else",
      "email": "thief@example.com",
      "mfa_enabled": true,
   }));

   assert_eq!(titles(app), [
      "Your account email was changed",
      "Your username was changed",
   ]);
});

scenario!(warns_when_discord_flags_the_account_as_spam, |app| {
   signed_in(app);
   app.dispatch("USER_UPDATE", &json!({
      "id": app.me().to_string(),
      "flags": 1 << 20,
   }));

   assert_eq!(titles(app), ["Discord marked your account as likely spam"]);
});

scenario!(ignores_someone_elses_profile_update, |app| {
   signed_in(app);
   app.dispatch("USER_UPDATE", &json!({
      "id": (app.me() + 1).to_string(),
      "username": "other",
      "mfa_enabled": false,
   }));

   assert!(titles(app).is_empty());
});
