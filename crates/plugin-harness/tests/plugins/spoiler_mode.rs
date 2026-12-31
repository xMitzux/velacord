use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::json;

fn post(app: &App, text: &str) -> (String, String) {
   let sent = app.post(json!({
      "content": text,
      "flags": 0,
      "attachments": [{ "filename": "cat.png" }],
   }));
   let sent = sent.expect("the message goes out");
   let read = |field: &str| sent.at(field).as_str().unwrap_or_default().to_owned();
   assert_eq!(sent.each("/attachments", "filename").len(), 1);
   (read("/content"), read("/attachments/0/filename"))
}

fn is(text: &str, file: &str) -> (String, String) {
   (text.to_owned(), file.to_owned())
}

#[test]
fn leaves_messages_alone_while_off() {
   with_plugin(|app| assert_eq!(post(app, "secret"), is("secret", "cat.png")));
}

#[test]
fn spoilers_text_and_files_while_on() {
   with_plugin(|app| {
      app.set("enabled", true);
      assert_eq!(post(app, "secret"), is("||secret||", "SPOILER_cat.png"));
   });
}

#[test]
fn keeps_spoilers_the_user_wrote() {
   with_plugin(|app| {
      app.set("enabled", true);
      assert_eq!(
         post(app, "the ||butler|| did it").0,
         "the ||butler|| did it"
      );
   });
}

#[test]
fn covers_a_link_too() {
   with_plugin(|app| {
      app.set("enabled", true);
      let (text, file) = post(app, "look https://example.com/page");
      assert_eq!(text.matches("||").count(), 2, "{text}");
      assert_eq!(file, "SPOILER_cat.png");
   });
}
