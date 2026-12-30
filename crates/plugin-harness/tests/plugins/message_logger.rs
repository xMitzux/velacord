use std::{
   env,
   fs,
   path::PathBuf,
   process::Command,
   thread,
   time::{
      Duration,
      Instant,
      SystemTime,
   },
};

use phoenix_runtime::{
   Decoration,
   discord,
};
use plugin_harness::{
   App,
   Message,
   Session,
   Setup,
   home,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

fn edits(app: &App) -> Duration {
   let text = "word ".repeat(380);
   let mut slow = Vec::new();
   for id in 1000..1600u64 {
      app.happens(&Message::new(id).text(&text).framed());
      let edited = Message::new(id).text(&format!("{text} edited")).framed();
      let edited = ("MESSAGE_UPDATE", edited.json().clone());
      let start = Instant::now();
      app.happens(edited);
      slow.push(start.elapsed());
   }
   for at in [0, 100, 200, 300, 400, 500, 599] {
      eprintln!("edit {at}: {:?}", slow[at]);
   }
   slow[500..].iter().sum::<Duration>() / 100
}

#[test]
fn stays_fast_with_a_full_history() {
   with_plugin(|app| {
      let late = edits(app);
      assert!(late < Duration::from_millis(10), "an edit took {late:?}");
   });
}

#[test]
fn stays_fast_when_the_history_is_saved() {
   with_plugin(|app| {
      app.set("keepAcrossRestarts", true);
      let late = edits(app);
      assert!(late < Duration::from_millis(10), "an edit took {late:?}");
   });
}

const CHILD: &str = "MESSAGE_LOGGER_CHILD";
const NAME: &str = "message-logger";
const ADA: u64 = 333;
const ROOM: u64 = 222;
const HOME: u64 = 444;

fn files() -> PathBuf {
   home().join("velacord")
}

fn time_now() -> u64 {
   let since = SystemTime::now()
      .duration_since(SystemTime::UNIX_EPOCH)
      .expect("this computer has the right time");
   u64::try_from(since.as_millis()).expect("the time fits")
}

struct Lab(Session);

fn lab(test: &str, settings: &Value, history: Option<&str>, body: impl FnOnce(&Lab)) {
   if env::var(CHILD).as_deref() != Ok(test) {
      let ran = Command::new(env::current_exe().expect("this test program knows where it is"))
         .args([
            &format!("message_logger::{test}"),
            "--exact",
            "--nocapture",
            "--test-threads=1",
         ])
         .env(CHILD, test)
         .output()
         .expect("this test program can start");
      assert!(
         ran.status.success(),
         "{}",
         String::from_utf8_lossy(&ran.stderr)
      );
      return;
   }
   if files().exists() {
      fs::remove_dir_all(files()).expect("an older run leaves");
   }
   fs::create_dir_all(files().join("storage")).expect("the storage folder");
   let choices = json!({ "enabled": [NAME], "settings": { NAME: settings } });
   fs::write(files().join("plugins.json"), choices.to_string()).expect("the settings are written");
   if let Some(history) = history {
      let stored = files().join("storage").join(format!("{NAME}.json"));
      fs::write(stored, format!("{{\"history:1\":{history}}}")).expect("the old list is written");
   }
   let setups = Setup::from_env().unwrap_or_else(|err| panic!("{err}"));
   let session = Session::start(&setups[0], NAME).unwrap_or_else(|err| panic!("{err}"));
   body(&Lab(session));
}

impl Lab {
   fn event(&self, name: &str, data: &Value) -> Option<Value> {
      while self.0.taken().is_some() {}
      let frame = format!(r#"{{"t":{name:?},"d":{data}}}"#);
      self.0.receive(&frame).expect("the plugin comes to rest");
      self
         .0
         .taken()
         .map(|taken| serde_json::from_str(&taken).expect("events are written as JSON"))
   }

   fn drawn(&self, spot: Decoration, id: u64) -> String {
      drop(phoenix_runtime::wasm_decorate(spot, id));
      self.0.wait().expect("the plugin comes to rest");
      phoenix_runtime::wasm_decorate(spot, id)
         .iter()
         .flat_map(|rendered| &rendered.pieces)
         .map(|piece| piece.text.clone())
         .collect::<Vec<_>>()
         .join("|")
   }

   fn marks(&self, id: u64) -> String {
      self.drawn(Decoration::MessageContentMarkup, id)
   }

   fn answer(&self, method: &str, path: &str, status: i32, body: &Value) -> (i32, Value) {
      let url = format!("https://discord.com/api/v9{path}");
      let watched = discord::expect_response(method, &url).expect("the plugin listens");
      let (status, body) =
         discord::tell_response_watchers(watched, status, body.to_string().into_bytes());
      self.0.wait().expect("the plugin comes to rest");
      (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
   }

   fn page(&self, query: &str, messages: &[Value]) -> Vec<u64> {
      let path = format!("/channels/{ROOM}/messages{query}");
      ids(&self.answer("GET", &path, 200, &json!(messages)).1)
   }

   fn saved(&self) -> Value {
      let stored = files().join("storage").join(format!("{NAME}.json"));
      let mut last = Value::Null;
      for _ in 0..40 {
         thread::sleep(Duration::from_millis(50));
         let text = fs::read(&stored).unwrap_or_default();
         let now = serde_json::from_slice::<Value>(&text).unwrap_or(Value::Null);
         if now == last && !now.is_null() {
            break;
         }
         last = now;
      }
      last["history:1"].clone()
   }

   fn set(&self, key: &str, value: phoenix_runtime::Chosen) {
      phoenix_runtime::set_setting(NAME, key, value);
      self.0.wait().expect("the plugin comes to rest");
   }
}

fn ids(list: &Value) -> Vec<u64> {
   list
      .as_array()
      .expect("a list")
      .iter()
      .map(|message| {
         let id = &message["id"];
         id.as_u64()
            .or_else(|| id.as_str()?.parse().ok())
            .expect("an ID")
      })
      .collect()
}

fn message(id: u64, content: &str) -> Value {
   json!({
      "id": id.to_string(),
      "channel_id": ROOM.to_string(),
      "guild_id": HOME.to_string(),
      "author": { "id": ADA.to_string(), "username": "ada", "global_name": "Ada" },
      "content": content,
      "timestamp": "2026-12-26T07:00:00.000000+00:00",
      "edited_timestamp": null,
      "attachments": [],
      "embeds": [],
      "mentions": [],
      "member": { "nick": "never kept" },
      "flags": 0
   })
}

fn deletion(id: u64) -> Value {
   json!({ "id": id.to_string(), "channel_id": ROOM.to_string(), "guild_id": HOME.to_string() })
}

fn keeping() -> Value {
   json!({ "keepAcrossRestarts": true, "daysToKeep": 0 })
}

fn old_list() -> String {
   let copy = json!({
      "id": "1454109000000000001",
      "channel_id": ROOM.to_string(),
      "guild_id": HOME.to_string(),
      "author": { "id": ADA.to_string(), "username": "ada", "global_name": "Ada" },
      "content": "see you at 8",
      "timestamp": "2025-12-26T07:00:00.000000+00:00",
      "edited_timestamp": null,
      "attachments": [],
      "embeds": [],
      "mentions": []
   })
   .to_string();
   let full = format!(
      r#"{{"id":1454109000000000001,"content":"see you at 8","attachments":[{{"id":555,"filename":"map.png"}}],"changes":[{{"text":"see you at 7","removed":false,"at":1766700000000,"since":1766699000000}},{{"text":"my_cat.png","removed":true,"at":1766700000000,"since":null}}],"deleted_at":1766700100000,"channel":222,"guild":444,"author":333,"bot":false,"message":{}}}"#,
      Value::from(copy)
   );
   [
      full.as_str(),
      r#"{"id":10,"content":"b","attachments":[],"changes":[{"text":"a","removed":false,"at":1766700000000}],"deleted_at":null,"channel":2,"guild":null,"author":3,"message":null}"#,
      r#"{"id":"11","content":"","attachments":[],"changes":[],"deleted_at":1766700000000,"channel":2,"guild":4,"author":null,"bot":null,"message":null}"#,
      r#"{"id":12,"content":"a broken change inside","attachments":[],"changes":[{"text":"kept","removed":false,"at":5},{"text":4}],"deleted_at":7}"#,
      r#"{"content":"no ID"}"#,
      r#"{"id":13,"content":"broken early version","attachments":[],"changes":[{"text":"x","removed":false,"at":0}],"deleted_at":null}"#,
      "null",
      r#"{"id":14,"content":"\ud83d\ude00 \u00fc \"quoted\" \\ back","attachments":[],"changes":[],"deleted_at":9,"channel":2,"guild":4,"author":5,"bot":null,"message":null}"#,
   ]
   .join(",")
}

#[test]
fn an_old_saved_list_loads_completely() {
   lab(
      "an_old_saved_list_loads_completely",
      &keeping(),
      Some(&format!("[{}]", old_list())),
      |lab| {
         assert_eq!(
            lab.marks(1_454_109_000_000_000_001),
            "Deleted \u{b7} <t:1766700100:t>|see you at 7 \u{b7} edited <t:1766700000:t>\nRemoved \
             my\\_cat.png \u{b7} <t:1766700000:t>"
         );
         assert_eq!(lab.marks(10), "a \u{b7} edited <t:1766700000:t>");
         assert_eq!(lab.marks(11), "Deleted \u{b7} <t:1766700000:t>");
         assert_eq!(
            lab.marks(12),
            "Deleted \u{b7} <t:0:t>|kept \u{b7} edited <t:0:t>"
         );
         assert_eq!(lab.marks(13), "");
         assert_eq!(lab.marks(14), "Deleted \u{b7} <t:0:t>");
         assert_eq!(lab.page("?limit=50", &[]), [1_454_109_000_000_000_001]);

         let before = serde_json::from_str::<Vec<Value>>(&format!("[{}]", old_list()))
            .expect("this list is written as JSON");
         lab.event("MESSAGE_CREATE", &message(2_000, "new"));
         assert_eq!(lab.event("MESSAGE_DELETE", &deletion(2_000)), None);
         let after = lab.saved();
         let saved = ids(&after);
         assert_eq!(saved, [12, 14, 10, 11, 1_454_109_000_000_000_001, 2_000]);
         let row = |id: u64| {
            after.as_array().expect("a list")
               [saved.iter().position(|saved| *saved == id).expect("a row")]
            .clone()
         };
         assert_eq!(row(1_454_109_000_000_000_001), before[0]);
         assert_eq!(row(14)["content"], "\u{1f600} \u{fc} \"quoted\" \\ back");
         assert_eq!(row(10)["changes"][0]["text"], "a");
         assert!(
            !row(2_000)["message"]
               .as_str()
               .expect("a copy")
               .contains("never kept")
         );
      },
   );
}

#[test]
fn a_full_old_list_stays_whole() {
   let long = "word ".repeat(300);
   let rows = (1..=512)
      .map(|id| {
         format!(
            r#"{{"id":{id},"content":"{long}","attachments":[],"changes":[],"deleted_at":{},"channel":222,"guild":444,"author":333,"bot":false,"message":null}}"#,
            1_766_700_000_000u64 + id
         )
      })
      .collect::<Vec<_>>();
   lab(
      "a_full_old_list_stays_whole",
      &keeping(),
      Some(&format!("[{}]", rows.join(","))),
      |lab| {
         lab.set("daysToKeep", phoenix_runtime::Chosen::Number(100_000.0));
         assert_eq!(ids(&lab.saved()), (1..=512).collect::<Vec<_>>());
      },
   );
}

#[test]
fn a_restart_brings_everything_back() {
   lab(
      "a_restart_brings_everything_back",
      &keeping(),
      None,
      |lab| {
         lab.event("MESSAGE_CREATE", &message(50, "first \u{fc} \u{1f600}"));
         let mut edited = message(50, "second");
         edited["edited_timestamp"] = "2026-12-26T08:00:00.000000+00:00".into();
         lab.event("MESSAGE_UPDATE", &edited);
         assert_eq!(lab.event("MESSAGE_DELETE", &deletion(50)), None);
         let before = lab.marks(50);
         assert!(
            before.contains("|first \u{fc} \u{1f600} \u{b7} edited <t:"),
            "{before}"
         );
         let saved = lab.saved();
         let sent = (50u64 >> 22) + 1_420_070_400_000;
         assert_eq!(saved[0]["changes"][0]["since"], sent);

         lab.0.turn(false).expect("the plugin stops");
         lab.0.turn(true).expect("the plugin starts");
         assert_eq!(lab.marks(50), before);
         assert_eq!(lab.page("", &[message(60, "still there")]), [60, 50]);
         assert_eq!(lab.saved(), saved);

         lab.set("keepAcrossRestarts", phoenix_runtime::Chosen::Switch(false));
         assert_eq!(lab.saved(), Value::Null);
         assert_eq!(lab.marks(50), before);
      },
   );
}

#[test]
fn a_removed_file_is_noted_once_and_stays() {
   lab(
      "a_removed_file_is_noted_once_and_stays",
      &keeping(),
      None,
      |lab| {
         let file = json!({ "id": "555", "filename": "cat.png", "url": "https://cdn.discordapp.com/attachments/1/555/cat.png" });
         let mut with_file = message(50, "look");
         with_file["attachments"] = json!([file]);
         lab.event("MESSAGE_CREATE", &with_file);
         for _ in 0..3 {
            let shown = lab
               .event("MESSAGE_UPDATE", &message(50, "look"))
               .expect("editing keeps going");
            assert_eq!(shown["attachments"], json!([file]));
         }
         let marks = lab.marks(50);
         assert_eq!(marks.matches("Removed cat.png").count(), 1, "{marks}");
         assert_eq!(
            lab.saved()[0]["attachments"],
            json!([{ "id": 555, "filename": "cat.png", "gone": true }])
         );

         lab.0.turn(false).expect("the plugin stops");
         lab.0.turn(true).expect("the plugin starts");
         let shown = lab
            .event("MESSAGE_UPDATE", &message(50, "look"))
            .expect("editing keeps going");
         assert_eq!(shown["attachments"], json!([file]));
         assert_eq!(lab.marks(50), marks);
      },
   );
}

#[test]
fn media_another_plugin_hides_is_not_removed() {
   lab(
      "media_another_plugin_hides_is_not_removed",
      &json!({}),
      None,
      |lab| {
         let file = json!({ "id": "555", "filename": "cat.png" });
         let mut with_file = message(50, "look");
         with_file["attachments"] = json!([file]);
         lab.event("MESSAGE_CREATE", &with_file);
         let mut hidden = message(50, "look");
         hidden["velacord_media_hidden"] = true.into();
         lab.event("MESSAGE_UPDATE", &hidden);
         assert_eq!(lab.marks(50), "");
         lab.event("MESSAGE_DELETE", &deletion(50));
         let path = format!("/channels/{ROOM}/messages");
         let (_, page) = lab.answer("GET", &path, 200, &json!([]));
         assert_eq!(page[0]["attachments"], json!([file]));
         assert!(page[0].get("velacord_media_hidden").is_none());
      },
   );
}

#[test]
fn deleted_messages_come_back_into_the_right_page() {
   lab(
      "deleted_messages_come_back_into_the_right_page",
      &json!({}),
      None,
      |lab| {
         for id in [10, 20, 30, 40, 50, 60] {
            lab.event("MESSAGE_CREATE", &message(id, &id.to_string()));
         }
         for id in [10, 30, 50] {
            assert_eq!(lab.event("MESSAGE_DELETE", &deletion(id)), None);
         }
         let there = |ids: &[u64]| ids.iter().map(|id| message(*id, "x")).collect::<Vec<_>>();
         assert_eq!(lab.page("?limit=2", &there(&[60, 40])), [60, 50, 40]);
         assert_eq!(lab.page("?limit=2&before=40", &there(&[20])), [30, 20, 10]);
         assert_eq!(lab.page("?limit=2&after=20", &there(&[60, 40])), [
            60, 50, 40, 30
         ]);
         assert_eq!(lab.page("?limit=2&around=40", &there(&[40, 20])), [
            40, 30, 20
         ]);
         let path = format!("/channels/{ROOM}/messages");
         assert_eq!(lab.answer("GET", &path, 403, &json!([])), (403, json!([])));
         let odd = json!([{ "id": "70" }]);
         assert_eq!(lab.answer("GET", &path, 200, &odd), (200, odd));
      },
   );
}

#[test]
fn a_cleared_chat_keeps_only_what_is_wanted() {
   let settings = json!({ "ignoreBots": false });
   lab(
      "a_cleared_chat_keeps_only_what_is_wanted",
      &settings,
      None,
      |lab| {
         let mut robot = message(20, "beep");
         robot["author"]["bot"] = true.into();
         let mut ignored = message(30, "skip");
         ignored["author"]["id"] = "8".into();
         for message in [&message(10, "keep"), &robot, &ignored, &message(40, "keep")] {
            lab.event("MESSAGE_CREATE", message);
         }
         lab.set("ignoreBots", phoenix_runtime::Chosen::Switch(true));
         lab.set(
            "ignoreUsers",
            phoenix_runtime::Chosen::Text("7, 8".to_owned()),
         );
         let mut all = deletion(0);
         all["ids"] = json!(["10", "20", "30", "40"]);
         let left = lab
            .event("MESSAGE_DELETE_BULK", &all)
            .expect("the others go on");
         assert_eq!(left["ids"], json!(["20", "30"]));
         assert!(lab.marks(10).starts_with("Deleted") && lab.marks(40).starts_with("Deleted"));
         assert_eq!(lab.marks(20) + &lab.marks(30), "");
         all["ids"] = json!(["10", "40"]);
         assert_eq!(lab.event("MESSAGE_DELETE_BULK", &all), None);
         assert_eq!(
            lab.event("MESSAGE_DELETE", &deletion(30)),
            Some(deletion(30))
         );
      },
   );
}

#[test]
fn a_refused_delete_takes_the_mark_back() {
   lab(
      "a_refused_delete_takes_the_mark_back",
      &json!({}),
      None,
      |lab| {
         lab.event("MESSAGE_CREATE", &message(10, "mine"));
         let path = format!("/channels/{ROOM}/messages/10");
         assert_eq!(
            lab.event(
               "MESSAGE_DELETE",
               &json!({ "id": "10", "channel_id": ROOM.to_string() })
            ),
            None
         );
         assert!(lab.marks(10).starts_with("Deleted"));
         lab.answer("DELETE", &path, 403, &json!({}));
         assert_eq!(lab.marks(10), "");
         lab.answer("DELETE", &path, 404, &json!({}));
         assert_eq!(lab.marks(10), "");
         while lab.0.taken().is_some() {}
         lab.answer("DELETE", &path, 204, &Value::Null);
         assert!(lab.marks(10).starts_with("Deleted"));
      },
   );
}

#[test]
fn a_deleted_message_is_put_back_whatever_comes_first() {
   lab(
      "a_deleted_message_is_put_back_whatever_comes_first",
      &json!({}),
      None,
      |lab| {
         for (id, event_first) in [(10, true), (20, false)] {
            lab.event("MESSAGE_CREATE", &message(id, "mine"));
            if event_first {
               assert_eq!(lab.event("MESSAGE_DELETE", &deletion(id)), None);
            }
            while lab.0.taken().is_some() {}
            lab.answer(
               "DELETE",
               &format!("/channels/{ROOM}/messages/{id}"),
               204,
               &Value::Null,
            );
            let frame = format!(
               r#"{{"t":"MESSAGE_CREATE","d":{}}}"#,
               message(99, "someone else")
            );
            let came_back = (0..40).any(|_| {
               thread::sleep(Duration::from_millis(50));
               lab.0.receive(&frame).expect("the plugin comes to rest");
               std::iter::from_fn(|| lab.0.taken())
                  .any(|event| event.contains("\"mine\"") && event.contains(&format!("\"{id}\"")))
            });
            assert!(came_back, "message {id} never came back");
            assert!(lab.marks(id).starts_with("Deleted"));
         }
      },
   );
}

#[test]
fn ordinary_messages_are_never_saved() {
   lab(
      "ordinary_messages_are_never_saved",
      &keeping(),
      None,
      |lab| {
         for id in 1..200 {
            lab.event("MESSAGE_CREATE", &message(id, "hello"));
         }
         assert_eq!(lab.saved(), Value::Null);
         let started = time_now();
         lab.event("MESSAGE_DELETE", &deletion(7));
         let saved = lab.saved();
         assert_eq!(ids(&saved), [7]);
         assert!(
            saved[0]["deleted_at"]
               .as_u64()
               .is_some_and(|at| at >= started)
         );
      },
   );
}

#[test]
fn a_history_that_is_full_keeps_working() {
   lab(
      "a_history_that_is_full_keeps_working",
      &keeping(),
      None,
      |lab| {
         let text = "word ".repeat(380);
         for id in 1000..1600 {
            lab.event("MESSAGE_CREATE", &message(id, &text));
            let mut edited = message(id, &format!("{text} edited"));
            edited["edited_timestamp"] = "2026-12-26T08:00:00.000000+00:00".into();
            lab.event("MESSAGE_UPDATE", &edited);
         }
         let saved = lab.saved();
         let kept = ids(&saved);
         assert_eq!(kept, (kept[0]..1600).collect::<Vec<_>>());
         assert!((900_000..=1_000_000).contains(&saved.to_string().len()));
         let before = lab.marks(1599);
         assert!(before.contains("edited"), "{before}");

         lab.0.turn(false).expect("the plugin stops");
         lab.0.turn(true).expect("the plugin starts");
         assert_eq!(lab.marks(1599), before);
         assert_eq!(lab.saved(), saved);

         let mut all = deletion(0);
         all["ids"] = (1500..1600u64)
            .map(|id| Value::from(id.to_string()))
            .collect();
         assert_eq!(lab.event("MESSAGE_DELETE_BULK", &all), None);
         assert!(lab.marks(1500).starts_with("Deleted") && lab.marks(1599).starts_with("Deleted"));
         assert!(lab.saved().as_array().is_some_and(|rows| {
            rows
               .iter()
               .all(|row| !row["deleted_at"].is_null() || row["id"].as_u64() < Some(1500))
         }));
      },
   );
}
