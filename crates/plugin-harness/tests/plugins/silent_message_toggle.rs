use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::json;

const SILENT: u64 = 1 << 12;

fn post(app: &App, text: &str) -> (String, bool) {
   let sent = app.post(json!({ "content": text, "flags": 0, "attachments": [] }));
   let sent = sent.expect("the message goes out");
   let flags = sent.at("/flags").as_u64().expect("the flags are a number");
   (
      sent.at("/content").as_str().unwrap_or_default().to_owned(),
      flags & SILENT != 0,
   )
}

#[test]
fn sends_a_prefixed_message_silently() {
   with_plugin(|app| assert_eq!(post(app, "!s hello"), ("hello".to_owned(), true)));
}

#[test]
fn notifies_for_the_message_after_a_silent_one() {
   with_plugin(|app| {
      post(app, "!s hello");
      assert!(!post(app, "hello").1);
   });
}

#[test]
fn silences_everything_when_set_to() {
   with_plugin(|app| {
      app.set("always", true);
      assert!(post(app, "hello").1);
   });
}
