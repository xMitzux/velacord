use std::time::{
   SystemTime,
   UNIX_EPOCH,
};

use phoenix_runtime::calendar::Moment;
use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const SETTINGS: &str = "PATCH /users/@me/guilds/700/settings";
const DAY: i64 = 86_400;

fn sign_in(app: &App) {
   let me = json!({ "id": app.me().to_string() });
   app.happens(("READY", json!({ "session_id": "session", "user": me })));
}

fn joined(app: &App, seconds_ago: i64) {
   let now = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .expect("the clock is right");
   let now = i64::try_from(now.as_secs()).expect("the time fits");
   let server = json!({
      "id": "700",
      "joined_at": Moment::at(now - seconds_ago).iso(),
      "owner_id": (app.me() + 1).to_string(),
   });
   app.happens(("GUILD_CREATE", server));
}

fn asked(app: &App) -> Vec<(bool, bool)> {
   let requests = app.requests();
   let bodies = requests.iter().map(|request| {
      let body = request
         .strip_prefix(SETTINGS)
         .unwrap_or_else(|| panic!("asked for {request}"));
      serde_json::from_str::<Value>(body).expect("the settings are JSON")
   });
   let switch = |body: &Value, name: &str| {
      body[name]
         .as_bool()
         .unwrap_or_else(|| panic!("{body} has no {name}"))
   };
   bodies
      .map(|body| (switch(&body, "muted"), switch(&body, "suppress_everyone")))
      .collect()
}

#[test]
fn mutes_a_server_the_account_just_joined() {
   with_plugin(|app| {
      app.returns(SETTINGS, 200);
      sign_in(app);
      joined(app, 0);
      joined(app, 0);
      assert_eq!(asked(app), [(true, true)]);
   });
}

#[test]
fn leaves_a_server_joined_long_ago() {
   with_plugin(|app| {
      sign_in(app);
      joined(app, DAY);
      assert_eq!(asked(app), []);
   });
}

#[test]
fn leaves_a_new_server_loud_when_set_to() {
   with_plugin(|app| {
      app.returns(SETTINGS, 200);
      app.set("guild", false);
      sign_in(app);
      joined(app, 0);
      assert_eq!(asked(app), [(false, true)]);
   });
}
