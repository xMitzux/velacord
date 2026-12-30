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

fn video(id: &str, accepted: &str, ends: &str) -> Value {
   json!({
      "id": id,
      "config": {
         "messages": { "quest_name": id },
         "expires_at": ends,
         "rewards_config": { "rewards": [{ "messages": { "name": format!("Reward {id}") } }] },
         "task_config_v2": { "tasks": { "WATCH_VIDEO": { "target": 1 } } },
      },
      "user_status": { "enrolled_at": accepted },
   })
}

fn accepted(minute: u8) -> String {
   format!("2026-01-02T03:0{minute}:05+00:00")
}

fn completed(mut quest: Value) -> Value {
   quest["user_status"]["completed_at"] = json!(DONE);
   quest
}

fn list(quests: &[Value]) -> Value {
   json!({ "quests": quests })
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
      let status = json!({ "enrolled_at": DONE, "completed_at": DONE });
      app.answers(LIST, quest("WATCH_VIDEO", status));
      app.wait(Duration::from_secs(4));
      assert_eq!(sent(app), [format!(r#"{place} {{"timestamp":5.0}}"#)]);
      assert_eq!(announced(app), [
         "Quest completed: Moon Garden: claim your reward in Discord"
      ]);
   });
}

#[test]
fn works_through_the_quests_in_the_order_they_were_accepted() {
   with_plugin(|app| {
      let ends = |year: u16| format!("{year}-01-02T03:04:05+00:00");
      let mut quests = [
         video("3", &accepted(3), &ends(2097)),
         video("1", &accepted(1), &ends(2099)),
         video("2", &accepted(2), &ends(2098)),
      ];
      app.answers(LIST, list(&quests));
      for id in ["1", "2", "3"] {
         let place = format!("POST /quests/{id}/video-progress");
         app.answers(&place, json!({ "completed_at": DONE }));
      }
      start_without_pauses(app);

      app.wait(Duration::from_secs(3));
      for at in [1, 2, 0] {
         quests[at] = completed(quests[at].take());
         app.answers(LIST, list(&quests));
         app.wait(Duration::from_secs(8));
      }
      let names = announced(app);
      let names = names.iter().map(|text| text.split(": ").nth(1).unwrap());
      assert_eq!(names.collect::<Vec<_>>(), ["1", "2", "3"]);
   });
}

#[test]
fn look_now_finds_a_quest_accepted_on_the_phone() {
   with_plugin(|app| {
      app.answers(LIST, list(&[]));
      start_without_pauses(app);
      app.wait(Duration::from_secs(1));
      let _ = app.command("questcomplete", "");
      assert_eq!(app.page().buttons(), ["Stop", "Look now"]);

      app.answers(
         LIST,
         quest("WATCH_VIDEO_ON_MOBILE", json!({ "enrolled_at": DONE })),
      );
      let place = "POST /quests/7/video-progress";
      app.answers(place, json!({ "completed_at": DONE }));
      app.page().press("Look now");
      app.wait(Duration::from_secs(9));
      assert_eq!(sent(app), [format!(r#"{place} {{"timestamp":5.0}}"#)]);
   });
}

#[test]
fn a_quest_accepted_during_another_one_shows_up_and_waits() {
   with_plugin(|app| {
      let ends = "2099-01-02T03:04:05+00:00";
      let first = video("11", &accepted(1), ends);
      app.answers(LIST, list(&[first.clone()]));
      start_without_pauses(app);
      app.wait(Duration::from_secs(1));
      let _ = app.command("questcomplete", "");

      app.answers(LIST, list(&[video("12", &accepted(2), ends), first]));
      let _ = app.hears("POST", "/quests/12/enroll", json!({ "enrolled_at": DONE }));
      app.wait(Duration::from_secs(1));
      let page = app.page();
      let texts = page.texts();
      let has = |wanted: &str| texts.iter().any(|text| text.starts_with(wanted));
      assert!(
         has("Watch the video, 0% done, being done now. Ends in"),
         "{texts:?}"
      );
      assert!(
         has("Watch the video, 0% done, waiting for its turn. Ends in"),
         "{texts:?}"
      );
      assert!(has("Working on: 11"), "{texts:?}");
   });
}

#[test]
fn a_quest_discord_has_not_counted_is_not_called_done() {
   with_plugin(|app| {
      let accepted = json!({ "enrolled_at": DONE });
      app.answers(LIST, quest("PLAY_ACTIVITY", accepted));
      app.answers("GET /users/@me/channels", json!([{ "id": "12" }]));
      app.answers(
         "POST /quests/7/heartbeat",
         json!({ "progress": { "PLAY_ACTIVITY": { "value": 5 } } }),
      );
      start_without_pauses(app);
      app.wait(Duration::from_secs(3));

      assert!(announced(app).is_empty(), "{:?}", announced(app));
      let _ = app.command("questcomplete", "");
      let page = app.page();
      let texts = page.texts();
      let counting = "Play the activity, 0% done, waiting for Discord to count it";
      assert!(texts.iter().any(|text| *text == counting), "{texts:?}");
   });
}

#[test]
fn a_game_stopped_halfway_is_ended_for_discord_too() {
   with_plugin(|app| {
      let mut long = quest("PLAY_ACTIVITY", json!({ "enrolled_at": DONE }));
      long["quests"][0]["config"]["task_config_v2"]["tasks"]["PLAY_ACTIVITY"]["target"] =
         json!(900);
      app.answers(LIST, long);
      app.answers("GET /users/@me/channels", json!([{ "id": "12" }]));
      let place = "POST /quests/7/heartbeat";
      app.answers(
         place,
         json!({ "progress": { "PLAY_ACTIVITY": { "value": 20 } } }),
      );
      start_without_pauses(app);
      app.wait(Duration::from_secs(2));
      let _ = app.command("questcomplete", "");
      app.page().press("Stop");
      app.wait(Duration::from_secs(21));
      let beat = |last: bool| format!(r#"{place} {{"stream_key":"call:12:1","terminal":{last}}}"#);
      assert_eq!(sent(app), [beat(false), beat(true)]);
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
         ("PLAY_ON_XBOX", json!({ "enrolled_at": DONE })),
         ("PLAY_ON_PLAYSTATION", json!({ "enrolled_at": DONE })),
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
fn the_window_shows_the_same_order_and_leaves_a_console_quest_to_you() {
   with_plugin(|app| {
      let mut console = quest("PLAY_ON_XBOX", json!({ "enrolled_at": DONE }));
      let console = console["quests"][0].take();
      let ends = "2099-01-02T03:04:05+00:00";
      app.answers(
         LIST,
         json!({ "quests": [
            console,
            video("12", &accepted(2), ends),
            video("11", &accepted(1), ends),
         ] }),
      );
      start_without_pauses(app);
      app.wait(Duration::from_secs(1));

      let _ = app.command("questcomplete", "");
      let page = app.page();
      let texts = page.texts();
      let place = |wanted: &str| {
         let found = texts.iter().position(|text| *text == wanted);
         found.unwrap_or_else(|| panic!("{wanted} is missing in {texts:?}"))
      };
      let console = "Play it yourself on a console linked to Discord, this can't be done for you";
      assert!(place("Reward 11") < place("Reward 12"), "{texts:?}");
      assert!(place("Reward 12") < place(console), "{texts:?}");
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
