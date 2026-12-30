use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   App,
   Voice,
   with_plugin,
};
use serde_json::json;

const STAGE: u64 = 41;
const FRAME: &str = "https://media.discordapp.net/stream-previews/7.jpg";

fn someone_streaming(app: &App, server: Option<u64>) -> u64 {
   let person = app.world().add_person();
   app.happens(Voice {
      person,
      server,
      channel: Some(STAGE),
      streams: true,
      ..Voice::default()
   });
   person
}

#[test]
fn shows_its_row_only_on_someone_streaming() {
   with_plugin(|app| {
      let row = app.row(WhereInMenu::User);
      assert_eq!(row.label(), "Look at the Stream's Picture");
      assert!(!row.shows_on(app.world().add_person()));

      let person = someone_streaming(app, Some(40));
      assert!(row.shows_on(person));

      app.happens(Voice {
         person,
         channel: Some(STAGE),
         ..Voice::default()
      });
      assert!(!row.shows_on(person));
   });
}

#[test]
fn opens_the_frame_discord_keeps_of_the_stream() {
   with_plugin(|app| {
      let person = someone_streaming(app, Some(40));
      let preview = format!("GET /streams/guild:40:{STAGE}:{person}/preview");
      app.answers(&preview, json!({ "url": FRAME }));
      app.row(WhereInMenu::User).press(person);

      let page = app.page();
      assert_eq!(
         (page.title(), page.images()),
         ("Stream Preview", vec![FRAME])
      );
      assert_eq!(app.requests(), [preview]);
   });
}

#[test]
fn reads_a_call_without_a_server() {
   with_plugin(|app| {
      let person = someone_streaming(app, None);
      app.row(WhereInMenu::User).press(person);
      assert_eq!(app.requests(), [format!(
         "GET /streams/call:{STAGE}:{person}/preview"
      )]);
   });
}

#[test]
fn says_when_a_stream_has_no_preview_yet() {
   with_plugin(|app| {
      let person = someone_streaming(app, Some(40));
      app.returns("GET /streams/*/preview", 404);
      app.row(WhereInMenu::User).press(person);
      assert_eq!(app.toasts(), ["There's no picture of this stream so far"]);
   });
}
