use plugin_harness::App;
use serde_json::{
   Value,
   json,
};

pub const SOMEBODY_ELSE: u64 = 77;

pub fn playing(game: &str) -> Value {
   json!([{ "type": 0, "name": game }])
}

pub fn listening(title: &str, artist: &str) -> Value {
   json!([{ "type": 2, "name": "Spotify", "details": title, "state": artist }])
}

pub fn signs_in(app: &App, account: u64, friends: &[u64], mine: &Value) {
   let friend = |id: &u64| json!({ "id": id.to_string(), "type": 1, "nickname": null });
   let friends = friends.iter().map(friend).collect::<Value>();
   app.happens((
      "READY",
      json!({
         "session_id": "session",
         "user": { "id": account.to_string() },
         "relationships": friends,
         "sessions": [{ "session_id": "all", "status": "online", "activities": mine }],
      }),
   ));
}

pub fn online(app: &App, friends: &[u64], activities: &Value) {
   let friend =
      |id: &u64| json!({ "user_id": id.to_string(), "status": "online", "activities": activities });
   let friends = friends.iter().map(friend).collect::<Value>();
   app.happens((
      "READY_SUPPLEMENTAL",
      json!({ "merged_presences": { "friends": friends, "guilds": [] }, "guilds": [] }),
   ));
}

pub fn starts(app: &App, friend: u64, activities: &Value) {
   app.happens((
      "PRESENCE_UPDATE",
      json!({ "user": { "id": friend.to_string() }, "status": "online", "activities": activities }),
   ));
}
