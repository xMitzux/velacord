use std::time::Duration;

use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const LIST: &str = "GET /quests/@me";
const DONE: &str = "2026-01-02T03:04:05+00:00";

fn quest(kind: &str, status: Value) -> Value {
   json!({ "quests": [{
      "id": "7",
      "config": {
         "messages": { "quest_name": "Moon Garden" },
         "rewards_config": { "rewards": [{ "messages": { "name": "700 Orbs" } }] },
         "task_config_v2": { "tasks": { kind: { "target": 5 } } },
      },
      "user_status": status,
   }] })
}

fn start_without_pauses(app: &App) {
   app.set("pauses", false);
   app.restart();
}

fn sent(app: &App) -> Vec<String> {
   let mut requests = app.requests();
   requests.retain(|request| request.starts_with("POST"));
   requests
}

fn announced(app: &App) -> Vec<String> {
   app.banners()
      .iter()
      .map(|banner| format!("{}: {}", banner.title, banner.body))
      .collect()
}

#[test]
fn watches_an_accepted_video_in_real_time() {
   with_plugin(|app| {
      let accepted = json!({ "enrolled_at": DONE });
      app.answers(LIST, quest("WATCH_VIDEO", accepted));
      let place = "POST /quests/7/video-progress";
      app.answers(place, json!({ "completed_at": DONE }));
      start_without_pauses(app);

      app.wait(Duration::from_secs(5));
      assert!(sent(app).is_empty(), "{:?}", sent(app));
      app.wait(Duration::from_secs(4));
      assert_eq!(sent(app), [format!(r#"{place} {{"timestamp":5.0}}"#)]);
      assert_eq!(announced(app), [
         "Quest completed: Moon Garden: claim your reward in Discord"
      ]);
   });
}

#[test]
fn tells_discord_when_an_activity_starts_and_ends() {
   with_plugin(|app| {
      let accepted = json!({ "enrolled_at": DONE });
      app.answers(LIST, quest("PLAY_ACTIVITY", accepted));
      app.answers("GET /users/@me/channels", json!([{ "id": "12" }]));
      let place = "POST /quests/7/heartbeat";
      app.answers(
         place,
         json!({ "progress": { "PLAY_ACTIVITY": { "value": 5 } } }),
      );
      start_without_pauses(app);

      app.wait(Duration::from_secs(3));
      let beat = |last: bool| format!(r#"{place} {{"stream_key":"call:12:1","terminal":{last}}}"#);
      assert_eq!(sent(app), [beat(false), beat(true)]);
   });
}

#[test]
fn leaves_quests_alone_that_are_not_accepted_or_cannot_be_done() {
   with_plugin(|app| {
      for (kind, status) in [
         ("WATCH_VIDEO", json!({})),
         ("STREAM_ON_DESKTOP", json!({ "enrolled_at": DONE })),
         (
            "WATCH_VIDEO",
            json!({ "enrolled_at": DONE, "completed_at": DONE }),
         ),
      ] {
         app.answers(LIST, quest(kind, status));
         start_without_pauses(app);
         app.wait(Duration::from_secs(8));
         assert!(sent(app).is_empty(), "{kind}: {:?}", sent(app));
      }
   });
}

#[test]
fn stops_when_told_to() {
   with_plugin(|app| {
      let accepted = json!({ "enrolled_at": DONE });
      app.answers(LIST, quest("WATCH_VIDEO", accepted));
      start_without_pauses(app);
      app.wait(Duration::from_secs(1));

      let _ = app.command("questcomplete", "");
      assert_eq!(app.page().title(), "Quest Completer");
      app.page().press("Stop");
      assert_eq!(app.page().buttons(), ["Start"]);
      app.wait(Duration::from_secs(8));
      assert!(sent(app).is_empty(), "{:?}", sent(app));
   });
}
