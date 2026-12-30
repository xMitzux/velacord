use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const DONE: &str = "2026-01-02T03:04:05+00:00";

fn quest(id: &str, name: &str, reward: &str, status: Value) -> Value {
   json!({
      "id": id,
      "config": {
         "messages": { "quest_name": name },
         "rewards_config": { "rewards": [{ "messages": { "name": reward } }] },
      },
      "user_status": status,
   })
}

fn chess(status: Value) -> Value {
   quest("1", "Play Chess", "Chess Decoration", status)
}

fn trailer(status: Value) -> Value {
   quest("2", "Watch a Trailer", "700 Orbs", status)
}

fn load(app: &App, quests: &[Value]) -> Vec<String> {
   let shown = app.loads("/quests/@me", json!({ "quests": quests }));
   let ids = shown.each("/quests", "id").into_iter();
   ids.filter_map(Value::as_str).map(str::to_owned).collect()
}

fn announced(app: &App) -> Vec<String> {
   app.banners()
      .iter()
      .map(|banner| format!("{}: {}", banner.title, banner.body))
      .collect()
}

#[test]
fn announces_a_quest_that_is_new_since_the_last_look() {
   with_plugin(|app| {
      load(app, &[chess(json!({}))]);
      assert!(app.banners().is_empty());

      load(app, &[chess(json!({})), trailer(json!({}))]);
      assert_eq!(announced(app), ["New quest: Watch a Trailer: 700 Orbs"]);
   });
}

#[test]
fn announces_a_quest_once_it_is_ready_to_claim() {
   with_plugin(|app| {
      load(app, &[chess(json!({}))]);
      for _ in 0..2 {
         load(app, &[chess(json!({ "completed_at": DONE }))]);
         assert_eq!(announced(app), [
            "A quest is ready for you: Play Chess: Chess Decoration"
         ]);
      }
   });
}

#[test]
fn leaves_claimed_quests_off_the_page_when_set_to() {
   with_plugin(|app| {
      let quests = [chess(json!({})), trailer(json!({ "claimed_at": DONE }))];
      assert_eq!(load(app, &quests), ["1", "2"]);

      app.set("hide", "claimed");
      assert_eq!(load(app, &quests), ["1"]);
   });
}
